"""Offline tests for standalone scheduling, exact identity and subprocess failures."""

import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import run_standalone as runner


class StandaloneTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.reports = self.root / "formal/reports"
        self.reports.mkdir(parents=True)
        self.out = runner.verify.new_evidence_run(self.root, "step-test")
        self.patches = [patch.object(runner, "ROOT", self.root),
                        patch.object(runner, "REPORT", self.reports / "standalone.json")]
        for item in self.patches:
            item.start()
            self.addCleanup(item.stop)

    def test_groups_are_explicit_and_separate_from_registered_suites(self):
        self.assertEqual(list(runner.GROUPS), ["admission", "rotation", "recovery_progress",
                                               "moving_target", "recovery_safety", "wallet_views",
                                               "performance", "p108"])
        self.assertEqual(len(runner.GROUPS["wallet_views"]), 5)
        self.assertEqual(len(runner.GROUPS["admission"]), 2)
        self.assertTrue(all("verify.py" not in row["argv"]
                            for commands in runner.GROUPS.values() for row in commands))
        for argv in ([], ["--all", "--group", "p108"], ["--group", "not-a-group"]):
            with self.subTest(argv=argv), self.assertRaises(SystemExit):
                runner.main(argv)

    def test_exit_code_propagates_continues_and_records_exact_identity(self):
        commands = [dict(name="failure", cwd=".", argv=["python3", "-B", "-c", "import sys;sys.exit(7)"]),
                    dict(name="success", cwd=".", argv=["python3", "-B", "-c", "print('ok')"])]
        with patch.dict(runner.GROUPS, {"admission": commands}), \
             patch.object(runner.plan_reruns, "source_identity", return_value=("a" * 40, "b" * 64)):
            code = runner.run(["admission"])
        self.assertEqual(code, 7)
        report = json.loads(runner.REPORT.read_text())
        self.assertEqual((report["head"], report["digest"]), ("a" * 40, "b" * 64))
        self.assertTrue(report["stable"])
        self.assertTrue(report["completed"])
        self.assertFalse(report["passed"])
        self.assertEqual([row["exit_code"] for row in report["checks"]], [7, 0])
        self.assertEqual(report["checks"][1]["log"],
                         report["output"] + "/admission-02.log")
        self.assertEqual(json.loads((self.root / report["output"] / "results.json").read_text()), report)
        self.assertIn("ok", (runner.ROOT / report["checks"][1]["log"]).read_text())

    def test_isolated_java_and_python_temporary_files(self):
        command = dict(name="tmp probe", cwd=".", argv=["python3", "-B", "-c",
            "import os,pathlib,tempfile; "
            "p=pathlib.Path(os.environ['TMPDIR']); "
            "assert p.is_dir() and os.environ['JAVA_TOOL_OPTIONS']=='-Djava.io.tmpdir='+str(p); "
            "assert tempfile.gettempdir()==str(p); print('isolated')"])
        with patch.dict(os.environ, {"_JAVA_OPTIONS": "-Djava.io.tmpdir=/tmp",
                                     "JDK_JAVA_OPTIONS": "-Djava.io.tmpdir=/tmp"}):
            row = runner.run_step("rotation", 1, command, self.out)
        self.assertTrue(row["ok"])
        self.assertIn("isolated", (runner.ROOT / row["log"]).read_text())

    def test_changed_source_cannot_be_reported_as_pass(self):
        commands = [dict(name="pass", cwd=".", argv=["python3", "-B", "-c", "pass"])]
        with patch.dict(runner.GROUPS, {"rotation": commands}), \
             patch.object(runner.plan_reruns, "source_identity",
                          side_effect=[("a" * 40, "b" * 64), ("a" * 40, "c" * 64)]):
            self.assertEqual(runner.run(["rotation"]), 1)
        report = json.loads(runner.REPORT.read_text())
        self.assertTrue(report["completed"])
        self.assertFalse(report["passed"])
        self.assertFalse(report["stable"])

    def test_all_skipped_discovery_is_not_success(self):
        directory = self.root / "formal/consensus/performance"
        directory.mkdir(parents=True)
        (directory / "test_cases.py").write_text(
            'import unittest\n@unittest.skip("unavailable")\n'
            'class Cases(unittest.TestCase):\n def test_one(self): pass\n')
        with patch.object(runner.plan_reruns, "source_identity", return_value=("a" * 40, "b" * 64)):
            self.assertEqual(runner.run(["performance"]), 1)
        report = json.loads(runner.REPORT.read_text())
        self.assertFalse(report["passed"])
        self.assertFalse(report["checks"][0]["ok"])
        self.assertEqual(report["checks"][0]["exit_code"], 0)
        log = (self.root / report["checks"][0]["log"]).read_text()
        self.assertIn("OK (skipped=1)", log)
        self.assertIn("Missing successful unittest summary", log)

    def test_discovery_allows_a_partial_skip(self):
        directory = self.root / "formal/consensus/performance"
        directory.mkdir(parents=True)
        (directory / "test_cases.py").write_text(
            'import unittest\nclass Cases(unittest.TestCase):\n'
            ' @unittest.skip("unavailable")\n def test_optional(self): pass\n'
            ' @unittest.expectedFailure\n def test_expected(self): self.fail("negative control")\n'
            ' def test_actual(self): self.assertEqual(2 + 2, 4)\n')
        with patch.object(runner.plan_reruns, "source_identity", return_value=("a" * 40, "b" * 64)):
            self.assertEqual(runner.run(["performance"]), 0)
        report = json.loads(runner.REPORT.read_text())
        self.assertTrue(report["passed"])
        self.assertIn("OK (skipped=1, expected failures=1)", (self.root / report["checks"][0]["log"]).read_text())

    def test_zero_test_summary_with_zero_process_exit_is_rejected(self):
        def empty_run(*_args, stdout, **_kwargs):
            stdout.write("Ran 0 tests in 0.000s\n\nOK\n")
            return type("Result", (), {"returncode": 0})()
        command = runner.step("empty discovery", ".", "-m", "unittest", "discover")
        with patch.object(runner.subprocess, "run", side_effect=empty_run):
            row = runner.run_step("performance", 1, command, self.out)
        self.assertEqual(row["exit_code"], 0)
        self.assertFalse(row["ok"])

    def test_ambiguous_skipped_subtest_summary_is_conservatively_rejected(self):
        directory = self.root / "formal/consensus/performance"
        directory.mkdir(parents=True)
        (directory / "test_cases.py").write_text(
            'import unittest\nclass Cases(unittest.TestCase):\n def test_mixed(self):\n'
            '  with self.subTest(part="optional"): self.skipTest("unavailable")\n'
            '  with self.subTest(part="actual"): self.assertEqual(2 + 2, 4)\n')
        with patch.object(runner.plan_reruns, "source_identity", return_value=("a" * 40, "b" * 64)):
            self.assertEqual(runner.run(["performance"]), 1)
        report = json.loads(runner.REPORT.read_text())
        self.assertEqual(report["checks"][0]["exit_code"], 0)
        self.assertFalse(report["passed"])
        log = (self.root / report["checks"][0]["log"]).read_text()
        self.assertIn("Ran 1 test", log)
        self.assertIn("OK (skipped=1)", log)

    def test_uncommitted_checkout_fails_before_overwriting_report(self):
        runner.REPORT.write_text("previous report")
        with patch.object(runner.plan_reruns, "source_identity", side_effect=ValueError("dirty")):
            with self.assertRaisesRegex(ValueError, "dirty"):
                runner.run(["p108"])
        self.assertEqual(runner.REPORT.read_text(), "previous report")

    def test_failed_to_launch_and_timeout_have_nonzero_outcomes(self):
        missing = dict(name="missing", cwd=".", argv=["/no/such/executable"])
        self.assertEqual(runner.run_step("admission", 1, missing, self.out)["exit_code"], 127)
        slow = dict(name="timeout", cwd=".", argv=["python3", "-B", "-c", "import time;time.sleep(1)"])
        self.assertEqual(runner.run_step("admission", 2, slow, self.out, timeout=0.02)["exit_code"], 124)


if __name__ == "__main__":
    unittest.main()
