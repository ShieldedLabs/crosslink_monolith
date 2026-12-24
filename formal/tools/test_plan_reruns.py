"""Planner regressions: no suites, no unsafe report reads, no review-only dependencies."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import plan_reruns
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

    def plan(self):
        with patch.object(verify, "planned_checks", return_value=self.rows):
            return plan_reruns.plan(self.properties, self.reports, "a" * 40, "b" * 64)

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

    def test_wrong_revision_unstable_and_incomplete_checks_fail_closed(self):
        self.report("FC-S002", head="0" * 40, stable=False,
                    checks=self.template["checks"][:1])
        problems = self.plan()["problems"]["FC-S002"]
        self.assertTrue(any("missing required checks" in issue for issue in problems))
        self.assertIn("wrong revision", problems)
        self.assertIn("unstable run", problems)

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
    def run_main(self, args, clean=True):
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
                                                              "problems": {}, "downstream_of": {},
                                                              "summary": {"valid": 1, "missing": 0,
                                                                          "failed": 0, "stale": 0,
                                                                          "invalid": 0}, "total": 1}), \
             redirect_stdout(stdout), redirect_stderr(stderr):
            try:
                code = plan_reruns.main(args)
            except SystemExit as error:
                code = error.code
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
