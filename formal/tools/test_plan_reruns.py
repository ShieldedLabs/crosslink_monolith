"""Planner regressions: no suites, no unsafe report reads, no review-only dependencies."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import plan_reruns
import check_reports
import human_review
import verify


class PlannerTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.reports = self.root / "formal/reports"
        self.reports.mkdir(parents=True)
        self.other = self.root / "elsewhere"
        self.other.mkdir()
        self.addCleanup(patch.stopall)
        patch.object(verify, "ROOT", self.root).start()
        patch.object(verify, "REPORTS", self.reports).start()
        self.properties = {
            "FC-S001": {"id": "FC-S001", "rule": {"id": "F1", "depends_on": []}},
            "FC-S002": {"id": "FC-S002", "rule": {"id": "F2", "depends_on": ["F1"]}},
            "FC-S006": {"id": "FC-S006", "depends_on": ["F2"]},
            "NET-S001": {"id": "NET-S001", "prerequisites": ["FC-S001"],
                         "review_with": ["FC-S002"]},
        }
        self.rows = [("Fast", "bounded model"), ("Medium", "writer replay")]
        self.template = dict(tier="all", checks=[dict(group=g, name=n, ok=True) for g, n in self.rows],
                             passed=True, stable=True, head="a" * 40, digest="b" * 64, dirty=False)
        for key in self.properties:
            self.report(key)

    def report(self, key, **changes):
        data = self.template | {"property": {"id": key}} | changes
        (self.reports / f"{key}.json").write_text(json.dumps(data))

    def plan(self, **options):
        with patch.object(verify, "planned_checks", return_value=self.rows):
            return plan_reruns.plan(self.properties, self.reports, "a" * 40, "b" * 64, **options)

    def test_scoped_report_ignores_coarse_freshness_gap_but_not_failure(self):
        self.properties["FC-S018"] = {"id": "FC-S018", "depends_on": ["F1"]}
        current = "c" * 64
        self.report("FC-S018", head="d" * 40, digest="historical", suite_digest=current)
        self.report("FC-S001", digest="stale")
        result = self.plan(suite_digests={"FC-S018": current})
        self.assertNotIn("FC-S018", result["selected"])
        self.assertEqual(result["reused_reports"]["FC-S018"]["tested_head"], "d" * 40)

        self.report("FC-S001", passed=False)
        result = self.plan(suite_digests={"FC-S018": current})
        self.assertIn("FC-S018", result["selected"])
        self.assertIn("FC-S018", self.plan(suite_digests={"FC-S018": "e" * 64})["selected"])

    def test_complete_selects_nothing(self):
        result = self.plan()
        self.assertEqual(result["selected"], [])
        self.assertEqual(result["summary"], dict(valid=4, missing=0, failed=0, stale=0, invalid=0))

    def test_missing_reaches_transitive_dependents_only(self):
        (self.reports / "FC-S001.json").unlink()
        result = self.plan()
        self.assertEqual(result["selected"], ["FC-S001", "FC-S002", "FC-S006"])
        self.assertEqual(result["problems"], {"FC-S001": ["missing report"]})
        self.assertEqual(result["downstream_of"], {"FC-S002": ["FC-S001"],
                                                   "FC-S006": ["FC-S001"]})
        self.assertEqual(result["summary"], dict(valid=3, missing=1, failed=0, stale=0, invalid=0))
        self.assertEqual(result["commands"]["FC-S006"], [
            "python3", "-B", "formal/tools/verify.py", "--property", "FC-S006",
            "--tier", "all", "--strict"])

    def test_failed_and_stale_input_selects_entire_affected_scope(self):
        checks = [self.template["checks"][0] | {"ok": False}, self.template["checks"][1]]
        self.report("FC-S002", checks=checks, passed=False)
        self.report("NET-S001", digest="old")
        result = self.plan()
        self.assertEqual(result["selected"], ["FC-S002", "FC-S006", "NET-S001"])
        self.assertIn("failed check", result["problems"]["FC-S002"])
        self.assertIn("mismatched input digest", result["problems"]["NET-S001"])
        self.assertNotIn("FC-S001", result["selected"])
        self.assertEqual(result["summary"], dict(valid=2, missing=0, failed=1, stale=1, invalid=0))

    def test_unstable_and_incomplete_checks_fail_closed_across_revisions(self):
        self.report("FC-S002", head="0" * 40, stable=False,
                    checks=self.template["checks"][:1])
        problems = self.plan()["problems"]["FC-S002"]
        self.assertTrue(any("missing required checks" in issue for issue in problems))
        self.assertIn("unstable run", problems)

    def test_matching_inputs_reuse_evidence_at_its_actual_tested_revision(self):
        self.report("FC-S002", head="c" * 40)
        path = self.reports / "FC-S002.json"
        original = path.read_bytes()
        result = self.plan()
        self.assertEqual(result["selected"], [])
        self.assertEqual(result["evidence_policy"], "checked-inputs")
        self.assertEqual(result["reused_reports"], {
            "FC-S002": {"tested_head": "c" * 40, "digest": "b" * 64}})
        self.assertEqual(result["source_head"], "a" * 40)
        self.assertEqual(path.read_bytes(), original)

    def test_exact_revision_option_keeps_commit_specific_validation(self):
        self.report("FC-S002", head="c" * 40)
        result = self.plan(exact_revision=True)
        self.assertEqual(result["evidence_policy"], "exact-revision")
        self.assertEqual(result["problems"]["FC-S002"], ["wrong revision"])
        self.assertEqual(result["categories"]["FC-S002"], "stale")
        self.assertEqual(result["selected"], ["FC-S002", "FC-S006"])
        self.assertEqual(result["reused_reports"], {})

    def test_failed_prior_revision_evidence_is_never_reused(self):
        self.report("FC-S002", head="c" * 40, passed=False)
        result = self.plan()
        self.assertIn("failed or missing pass flag", result["problems"]["FC-S002"])
        self.assertEqual(result["selected"], ["FC-S002", "FC-S006"])
        self.assertNotIn("FC-S002", result["report_provenance"])

    def test_invalid_report_is_distinct_from_failed_and_stale(self):
        (self.reports / "FC-S001.json").write_text("{")
        result = self.plan()
        self.assertEqual(result["categories"]["FC-S001"], "invalid")
        self.assertEqual(result["summary"], dict(valid=3, missing=0, failed=0, stale=0, invalid=1))

    def test_symlink_file_and_directory_are_rejected_without_reading(self):
        (self.reports / "FC-S001.json").unlink()
        (self.other / "report.json").write_text("private fixture")
        (self.reports / "FC-S001.json").symlink_to(self.other / "report.json")
        with self.assertRaisesRegex(ValueError, "unsafe report file"):
            self.plan()
        (self.reports / "FC-S001.json").unlink()
        (self.reports / "linked").symlink_to(self.other, target_is_directory=True)
        with self.assertRaisesRegex(ValueError, "unsafe reports directory"):
            plan_reruns.safe_reports_dir(self.reports / "linked")
        with self.assertRaisesRegex(ValueError, "under formal/reports"):
            plan_reruns.safe_reports_dir(self.other)
        with self.assertRaisesRegex(ValueError, "unsafe reports directory"):
            plan_reruns.safe_reports_dir(self.reports / ".." / "elsewhere")

    def test_relative_reports_path_and_missing_directory(self):
        self.assertEqual(plan_reruns.safe_reports_dir(Path("formal/reports")), self.reports)
        with self.assertRaisesRegex(ValueError, "unsafe reports directory"):
            plan_reruns.safe_reports_dir(Path("formal/reports/absent"))

    def test_unknown_executable_dependency_or_id_refused(self):
        self.properties["FC-S002"]["rule"]["depends_on"] = ["Unknown"]
        with self.assertRaisesRegex(ValueError, "unknown rule dependencies"):
            self.plan()
        self.properties["FC-S002"]["rule"]["depends_on"] = ["F1"]
        self.properties["UNREGISTERED"] = {"id": "UNREGISTERED"}
        with self.assertRaisesRegex(ValueError, "unrunnable registered"):
            self.plan()


@unittest.skipUnless(shutil.which("git"), "Git is unavailable")
class ReviewCommitWorkflowTests(unittest.TestCase):
    def test_two_answer_only_commits_reuse_evidence_but_checked_changes_require_reruns(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            reports = root / "formal/reports"
            reports.mkdir(parents=True)
            (root / ".gitignore").write_text("formal/reports/\n")
            catalogue = ('[[property]]\nid = "NET-S001"\ntitle = "Synthetic requirement"\n'
                         'category = "Safety"\norigin = "Planner fixture"\n'
                         'requirement = "Keep the prefix."\ndirectory = "formal/spec"\n')
            inputs = {
                "requirement": ("formal/properties.toml", catalogue,
                                catalogue.replace("Keep the prefix.", "Keep the verified prefix.")),
                "specification": ("formal/spec/Rule.tla",
                                  "---- MODULE Rule ----\nSafe == TRUE\n====\n",
                                  "---- MODULE Rule ----\nSafe == FALSE\n====\n"),
                "implementation": ("tenderlink/src/lib.rs", "fn keep_prefix() {}\n",
                                   "fn keep_prefix() -> bool { false }\n"),
                "checker": ("formal/tools/checker_fixture.py", "EXPECTED = True\n", "EXPECTED = False\n"),
            }
            for path, content, _ in inputs.values():
                target = root / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(content)

            def git(*args):
                return subprocess.check_output([
                    "git", "-c", "core.hooksPath=/dev/null", "-c", "commit.gpgsign=false",
                    "-c", "user.name=Planner fixture", "-c", "user.email=fixture@example.invalid",
                    *args], cwd=root, text=True, stderr=subprocess.PIPE).strip()

            def commit(message):
                git("add", "--all")
                git("commit", "-qm", message)
                return git("rev-parse", "HEAD")

            git("init", "-q", "--initial-branch=dev")
            tested_head = commit("Synthetic checked inputs")
            properties = human_review.load_catalogue(root)
            rows = [("Fast", "synthetic model check")]
            with patch.object(verify, "ROOT", root), \
                    patch.object(verify, "planned_checks", return_value=rows):
                digest = verify.fingerprint()
                path = reports / "NET-S001.json"
                path.write_text(json.dumps(dict(
                    property={"id": "NET-S001"}, tier="all", passed=True, stable=True,
                    dirty=False, head=tested_head, digest=digest,
                    checks=[dict(group=g, name=n, ok=True) for g, n in rows])))
                original = path.read_bytes()

                def planned(exact=False):
                    return plan_reruns.plan(properties, reports, git("rev-parse", "HEAD"),
                                            verify.fingerprint(), exact_revision=exact)

                for number, verdict in [(1, "agree"), (2, "disagree")]:
                    answer = root / f"reviews/human/fixture/answer-{number}.toml"
                    answer.parent.mkdir(parents=True, exist_ok=True)
                    question = dict(id="synthetic-intent", prompt="Keep the prefix?",
                                    options=["Agree", "Disagree"])
                    batch = dict(
                        version=1, reviewer="fixture", revision=git("rev-parse", "HEAD"),
                        mode="overview", origin="interactive",
                        started="2026-12-25T04:00:00+00:00",
                        completed=f"2026-12-25T04:0{number}:00+00:00",
                        review=[dict(property="NET-S001", aspect="intent", target="", verdict=verdict,
                                     fingerprint=human_review.fingerprint(
                                         properties["NET-S001"], "intent", root=root)["digest"],
                                     question_id=question["id"], question_prompt=question["prompt"],
                                     question_options=question["options"],
                                     question_digest=human_review.digest(question),
                                     answer=f"Synthetic {verdict} answer", note="Synthetic judgement")])
                    human_review.validate_session(batch, properties)
                    answer.write_text(human_review.render_toml(batch))
                    head = commit(f"Synthetic review answers {number}")
                    self.assertNotEqual(head, tested_head)
                    self.assertEqual(verify.fingerprint(), digest)
                    result = planned()
                    self.assertEqual(result["selected"], [])
                    self.assertEqual(result["reused_reports"]["NET-S001"]["tested_head"], tested_head)
                    self.assertEqual(planned(exact=True)["selected"], ["NET-S001"])
                    self.assertEqual(check_reports.check_reports(
                        properties, reports, head, digest)["NET-S001"], ["wrong revision"])
                    self.assertEqual(path.read_bytes(), original)

                for label, (relative, content, changed) in inputs.items():
                    with self.subTest(changed=label):
                        target = root / relative
                        target.write_text(changed)
                        commit(f"Change synthetic {label}")
                        result = planned()
                        self.assertEqual(result["selected"], ["NET-S001"])
                        self.assertIn("mismatched input digest", result["problems"]["NET-S001"])
                        self.assertEqual(result["reused_reports"], {})
                        target.write_text(content)
                        commit(f"Restore synthetic {label}")
                        self.assertEqual(planned()["selected"], [])
                        self.assertEqual(path.read_bytes(), original)


class RegisteredScopeTests(unittest.TestCase):
    def test_rule_dependents_and_review_links_do_not_expand(self):
        properties = verify.registry()
        graph = plan_reruns.dependency_graph(properties)
        self.assertIn("FC-S006", graph["FC-S002"])  # Derived check of F2 and L1.
        self.assertIn("TL-L001", graph["TL-S011"])
        self.assertIn("TL-A001", graph["TL-S003"])
        self.assertEqual(graph["NET-S001"], set())
        # The catalogue's design links do not make the seed suite executable here.
        self.assertNotIn("NET-S001", graph["FC-S001"])


class CLITests(unittest.TestCase):
    def run_main(self, args, clean=True, reused=None):
        stdout, stderr = io.StringIO(), io.StringIO()
        def version(*parts):
            if "status" in parts:
                return "" if clean else " M formal/tools/verify.py"
            return "a" * 40
        with patch.object(verify, "version", side_effect=version), \
             patch.object(verify, "fingerprint", return_value="b" * 64), \
             patch.object(verify, "registry", return_value={"NET-S001": {"id": "NET-S001"}}), \
             patch.object(plan_reruns, "safe_reports_dir", return_value=Path("/tmp")), \
             patch.object(plan_reruns, "plan", return_value={"selected": [], "commands": {},
                                                              "evidence_policy": "exact-revision" if "--exact-revision" in args else "checked-inputs",
                                                              "reused_reports": reused or {},
                                                              "problems": {}, "downstream_of": {},
                                                              "summary": {"valid": 1, "missing": 0,
                                                                          "failed": 0, "stale": 0,
                                                                          "invalid": 0}, "total": 1}) as planner, \
             redirect_stdout(stdout), redirect_stderr(stderr):
            try:
                code = plan_reruns.main(args)
            except SystemExit as error:
                code = error.code
            self.plan_call = planner.call_args
        return code, stdout.getvalue(), stderr.getvalue()

    def test_explicit_identity_and_no_execution(self):
        args = ["--source-head", "a" * 40, "--source-digest", "b" * 64]
        code, output, _ = self.run_main(args)
        self.assertEqual(code, 0)
        self.assertIn("Selected: 0/1", output)
        self.assertIn("Baseline: 1/1 valid", output)
        code, output, _ = self.run_main([*args, "--summary-only"])
        self.assertEqual(code, 0)
        self.assertIn("Baseline: 1/1 valid", output)
        self.assertNotIn("--property", output)
        code, output, _ = self.run_main([*args, "--json"])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(output)["selected"], [])

    def test_exact_revision_flag_and_reused_provenance_are_explicit(self):
        args = ["--source-head", "a" * 40, "--source-digest", "b" * 64]
        code, output, _ = self.run_main(args, reused={
            "NET-S001": {"tested_head": "c" * 40, "digest": "b" * 64}})
        self.assertEqual(code, 0)
        self.assertFalse(self.plan_call.kwargs["exact_revision"])
        self.assertIn("Evidence policy: checked-inputs", output)
        self.assertIn("tested at " + "c" * 40, output)
        code, output, _ = self.run_main([*args, "--exact-revision"])
        self.assertEqual(code, 0)
        self.assertTrue(self.plan_call.kwargs["exact_revision"])
        self.assertIn("Evidence policy: exact-revision", output)

    def test_show_source_and_missing_or_mismatched_identity(self):
        code, output, _ = self.run_main(["--show-source"])
        self.assertEqual(code, 0)
        self.assertIn("source_digest=" + "b" * 64, output)
        for args in ([], ["--source-head", "a" * 40],
                     ["--source-head", "a" * 40, "--source-digest", "0" * 64]):
            with self.subTest(args=args):
                code, _, error = self.run_main(args)
                self.assertEqual(code, 2)
                self.assertIn("Cannot plan reruns", error)

    def test_changed_checkout_during_planning_refused(self):
        state = iter(["b" * 64, "c" * 64])
        stdout, stderr = io.StringIO(), io.StringIO()
        with patch.object(verify, "version", side_effect=lambda *parts: "" if "status" in parts else "a" * 40), \
             patch.object(verify, "fingerprint", side_effect=lambda: next(state)), \
             patch.object(verify, "registry", return_value={"NET-S001": {"id": "NET-S001"}}), \
             patch.object(plan_reruns, "safe_reports_dir", return_value=Path("/tmp")), \
             patch.object(plan_reruns, "plan", return_value={"selected": []}), \
             redirect_stdout(stdout), redirect_stderr(stderr):
            with self.assertRaises(SystemExit) as error:
                plan_reruns.main(["--source-head", "a" * 40, "--source-digest", "b" * 64])
        self.assertEqual(error.exception.code, 2)
        self.assertIn("changed while planning", stderr.getvalue())
        self.assertEqual(stdout.getvalue(), "")

    def test_dirty_checkout_refused_even_for_show_source(self):
        code, _, error = self.run_main(["--show-source"], clean=False)
        self.assertEqual(code, 2)
        self.assertIn("uncommitted changes", error)


if __name__ == "__main__":
    unittest.main()
