"""Long B3/B4 replay budgets preserve every synthetic observation and TLC failure."""

from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

import participation
import replay


class LongReplayBudget(unittest.TestCase):
    def test_only_long_b3_or_b4_gets_a_larger_bounded_budget(self):
        for rule, count, expected in (("B3", 1999, 120), ("B3", 2000, 600),
                                      ("B3", 2029, 600), ("B4", 1999, 120),
                                      ("B4", 2000, 600), ("B4", 2029, 600),
                                      ("B2", 2029, 120), ("F1", 2029, 120)):
            with self.subTest(rule=rule, count=count):
                self.assertEqual(replay.tlc_budget(rule, count), expected)
        self.assertLess(replay.tlc_budget("B4", 2029), 1800)

    def test_long_replay_keeps_all_rows_and_propagates_nonzero_exit(self):
        rows = [{"sequence": n} for n in range(1, 2030)]
        for rule in ("B3", "B4"):
            with self.subTest(rule=rule):
                seen = []

                def check(command, **options):
                    self.assertEqual(command[1:], ["-workers", "1", "-config", rule + ".cfg", "Replay.tla"])
                    self.assertEqual(options["timeout"], 600)
                    model = (Path(options["cwd"]) / "Replay.tla").read_text(encoding="utf-8")
                    self.assertEqual(model.count("sequence |->"), len(rows))
                    self.assertIn("sequence |-> 2029", model)
                    seen.append(True)
                    return subprocess.CompletedProcess(command, 12, "synthetic TLC failure")

                with patch.object(participation, "participation_rows", return_value=rows), \
                     patch.object(replay.subprocess, "run", side_effect=check):
                    result = replay.replay("synthetic observation input", rule)
                self.assertEqual(seen, [True])
                self.assertEqual(result.returncode, 12)
                self.assertEqual(result.stdout, "synthetic TLC failure")

    def test_timeout_is_not_a_pass(self):
        for rule in ("B3", "B4"):
            with self.subTest(rule=rule), \
                 patch.object(participation, "participation_rows", return_value=[{"sequence": 1}]), \
                 patch.object(replay.subprocess, "run", side_effect=subprocess.TimeoutExpired("tlc", 120)):
                with self.assertRaises(subprocess.TimeoutExpired):
                    replay.replay("synthetic observation input", rule)


if __name__ == "__main__":
    unittest.main()
