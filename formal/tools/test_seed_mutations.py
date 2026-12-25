"""Mutation inventories and libtest failures must fail closed before expensive replay."""

import importlib.util
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import tomllib
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location(
    "seed_mutations", ROOT / "zebra-crosslink/peer-networking/formal/seed_networking/mutations/run.py")
runner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(runner)


class InventoryTests(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.path = self.root / runner.SOURCES[0]
        self.path.parent.mkdir(parents=True)
        self.path.write_text("before\n")
        self.edit = dict(name="control", source=runner.SOURCES[0], before="before", after="after",
                         case="CallbackTwice", failure="session mismatch")

    def test_current_inventory_preserves_callback_classification(self):
        inventory = tomllib.loads((runner.HERE / "cases.toml").read_text())["mutation"]
        prepared = runner.prepare(ROOT, inventory)
        self.assertEqual(len(prepared), 4)
        edit, _, original, changed = next(row for row in prepared if row[0]["name"] == "ignore-callback")
        self.assertEqual(edit["before"],
                         "let inbound = self.connecting.remove(&peer).is_none() && !lease_retiring;")
        self.assertEqual(changed.replace(edit["after"], edit["before"], 1), original)
        self.assertEqual(edit["after"],
                         "if self.connecting.contains_key(&peer) { return; }\n                " + edit["before"])

    def test_stale_ambiguous_unchanged_and_colliding_edits_are_rejected(self):
        for text, before, after in (("absent", "before", "after"),
                                    ("before before", "before", "after"),
                                    ("before", "before", "before"),
                                    ("before after", "before", "after"),
                                    ("ba", "b", "a")):
            with self.subTest(text=text, before=before, after=after):
                self.path.write_text(text)
                with self.assertRaises(ValueError):
                    runner.prepare(self.root, [{**self.edit, "before": before, "after": after}])
                self.assertEqual(self.path.read_text(), text)

    def test_empty_duplicate_or_escaping_inventory_is_rejected(self):
        for inventory in ([], [self.edit, self.edit], [{**self.edit, "name": "baseline"}],
                          [{**self.edit, "name": "../escape"}], [{**self.edit, "after": ""}],
                          [{**self.edit, "source": "other.rs"}]):
            with self.subTest(inventory=inventory), self.assertRaises(ValueError):
                runner.prepare(self.root, inventory)

    def test_symlink_outside_sandbox_is_rejected(self):
        self.path.unlink()
        self.path.symlink_to(ROOT / runner.SOURCES[0])
        with self.assertRaisesRegex(ValueError, "outside copied sources"):
            runner.prepare(self.root, [self.edit])

    def test_all_edits_are_checked_before_baseline(self):
        with patch.object(runner, "sandbox"), patch.object(runner, "prepare", side_effect=ValueError("stale")), \
                patch.object(runner, "attempt") as attempt:
            with self.assertRaisesRegex(ValueError, "stale"):
                runner.run(self.root / "cases.json", self.root / "output")
        attempt.assert_not_called()


class ResultTests(unittest.TestCase):
    def log(self, failed=False):
        return ("running 1 test\ntest replay_seed_scenarios ... " + ("FAILED" if failed else "ok")
                + "\n" + ("scenario CallbackTwice: session mismatch\n" if failed else "")
                + "test result: " + ("FAILED. 0 passed; 1 failed;" if failed else "ok. 1 passed; 0 failed;")
                + " 0 ignored; 0 measured; 7 filtered out; finished in 0.00s\n")

    def test_exact_named_pass_and_failure(self):
        self.assertTrue(runner.completed_test(self.log()))
        self.assertTrue(runner.completed_test(self.log(True), failed=True))
        self.assertTrue(runner.completed_test(self.log().replace("\n", "\r\n")))

    def test_wrong_counts_names_ignored_or_multiple_runs_are_rejected(self):
        for failed in (False, True):
            log = self.log(failed)
            for bad in (log.replace("1 passed", "11 passed"), log.replace("1 failed", "11 failed"),
                        log.replace("replay_seed_scenarios", "unrelated"),
                        log.replace("... ok", "... ignored").replace("... FAILED", "... ignored"),
                        log.replace("running 1 test", "running 0 tests"),
                        log.replace("0 ignored", "1 ignored"), log + log,
                        log.replace("1 passed", "0 passed").replace("... ok", "... ignored"),
                        log.replace("test result:", "incomplete result:")):
                if bad != log:
                    with self.subTest(failed=failed, log=bad):
                        self.assertFalse(runner.completed_test(bad, failed))

    def outcome(self, code, log, mutation):
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            cases = root / "cases.json"
            cases.write_text("{}")
            out = root / "out"
            out.mkdir()
            result = subprocess.CompletedProcess([], code, stdout=log)
            with patch.object(runner.subprocess, "run", return_value=result), patch("builtins.print"):
                return runner.attempt(root, out, cases, mutation)["outcome"]

    def test_compile_failure_wrong_reason_and_failed_baseline_never_pass(self):
        mutation = dict(name="ignore-callback", case="CallbackTwice", failure="session mismatch")
        self.assertEqual(self.outcome(101, self.log(True), mutation), "detected")
        for log in ("error: could not compile\nscenario CallbackTwice: session mismatch\n1 failed\n",
                    self.log(True) + "error: could not compile\n",
                    self.log(True).replace("session mismatch", "unrelated failure"),
                    self.log(True).replace("CallbackTwice", "OtherCase"),
                    self.log(True).replace("scenario CallbackTwice:", "source contains scenario CallbackTwice:")):
            with self.subTest(log=log):
                self.assertEqual(self.outcome(101, log, mutation), "error")
        self.assertEqual(self.outcome(101, self.log(True), None), "error")
        self.assertEqual(self.outcome(0, self.log(True), None), "error")
        self.assertEqual(self.outcome(0, self.log(), mutation), "survived")


if __name__ == "__main__":
    unittest.main()
