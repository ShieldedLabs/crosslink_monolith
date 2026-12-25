"""Preserve reproducible TLC inputs on timeout without turning errors into passes."""

import importlib.util
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "consensus_checks", Path(__file__).resolve().parents[1] / "consensus/checks.py")
checks = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checks)


class TimeoutEvidenceTests(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.module = self.root / "Example.tla"
        self.module.write_text("---- MODULE Example ----\nCONSTANT Rows\n====\n")
        self.config = self.root / "Example.cfg"
        self.config.write_text("CONSTANT Rows <- Observations\n")
        self.dependency = self.root / "Dependency.tla"
        self.dependency.write_text("---- MODULE Dependency ----\n====\n")
        self.evidence = self.root / "evidence"

    def test_timeout_keeps_all_inputs_and_partial_output(self):
        for output in (b"Progress\npartial \xe2", "Progress\npartial text", None):
            with self.subTest(output=output):
                error = subprocess.TimeoutExpired(["tlc"], 180, output=output)
                before = set(self.evidence.glob("*"))
                with patch.dict(os.environ, FORMAL_EVIDENCE_DIR=str(self.evidence)), \
                        patch.object(checks.subprocess, "run", side_effect=error):
                    with self.assertRaises(subprocess.TimeoutExpired) as raised:
                        checks.tlc(self.module, self.config, self.dependency,
                                   records=["[n |-> 1]", "[n |-> 2]", "[n |-> 3]"])
                self.assertIs(raised.exception, error)
                saved, = set(self.evidence.iterdir()) - before
                for original in (self.module, self.config, self.dependency):
                    self.assertEqual((saved / original.name).read_bytes(), original.read_bytes())
                replay = (saved / "Replay.tla").read_text()
                for i in range(1, 4):
                    self.assertIn(f"[n |-> {i}]", replay)
                expected = output.decode("utf-8", errors="replace") if isinstance(output, bytes) else output or ""
                self.assertEqual((saved / "tlc.log").read_text(), expected)
                meta = json.loads((saved / "timeout.json").read_text())
                self.assertEqual(meta["records"], 3)
                self.assertEqual(meta["timeout_seconds"], 180)
                self.assertEqual(meta["command"][-1], "Replay.tla")
                self.assertTrue(any(str(saved) in note for note in error.__notes__))

    def test_saving_failure_does_not_replace_the_timeout(self):
        self.evidence.write_text("not a directory")
        error = subprocess.TimeoutExpired(["tlc"], 180)
        with patch.dict(os.environ, FORMAL_EVIDENCE_DIR=str(self.evidence)), \
                patch.object(checks.subprocess, "run", side_effect=error):
            with self.assertRaises(subprocess.TimeoutExpired) as raised:
                checks.tlc(self.module, self.config)
        self.assertIs(raised.exception, error)
        self.assertIn("Could not preserve", error.__notes__[0])

    def test_completed_checks_keep_their_result_and_clean_temporary_inputs(self):
        for code in (0, 12):
            with self.subTest(code=code):
                result = subprocess.CompletedProcess(["tlc"], code, stdout="result")
                with patch.dict(os.environ, FORMAL_EVIDENCE_DIR=str(self.evidence)), \
                        patch.object(checks.subprocess, "run", return_value=result) as run:
                    self.assertIs(checks.tlc(self.module, self.config), result)
                directory = Path(run.call_args.kwargs["cwd"])
                self.assertIn(f'-Djava.io.tmpdir="{directory}"',
                              run.call_args.kwargs["env"]["JAVA_TOOL_OPTIONS"])
                self.assertFalse(Path(run.call_args.kwargs["cwd"]).exists())
                self.assertFalse(self.evidence.exists())


if __name__ == "__main__":
    unittest.main()
