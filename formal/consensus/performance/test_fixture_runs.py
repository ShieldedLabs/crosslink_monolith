"""Toy matrix reproducibility and coverage checks (not performance evidence)."""

import hashlib
import tempfile
import unittest
from pathlib import Path

from compare import compare_files
from fixture_runs import BUILD, fixture, generate, workloads
from measure import summarize


class FixtureRunsTests(unittest.TestCase):
    def test_full_matrix_varies_all_declared_axes_and_repeats_deterministically(self):
        with tempfile.TemporaryDirectory() as first, tempfile.TemporaryDirectory() as second:
            left = generate(first)
            right = generate(second)
            self.assertEqual(len(left), 128)
            self.assertEqual([p.name for p in left], [p.name for p in right])
            self.assertEqual([hashlib.sha256(p.read_bytes()).digest() for p in left],
                             [hashlib.sha256(p.read_bytes()).digest() for p in right])
            report = compare_files(left)
            self.assertTrue(report["synthetic"])
            self.assertEqual(len(report["groups"]), 64)
            self.assertTrue(all(group["repeats"] == [0, 1] for group in report["groups"]))
            for field in next(workloads()):
                self.assertEqual(len({group["workload"][field] for group in report["groups"]}), 2)
            self.assertTrue(any(row["metrics"]["safe_voting_outstanding_age_ns"] is not None
                                and row["metrics"]["reconnect_to_convergence_ns"] is not None
                                for row in report["runs"]))
            self.assertTrue(any(row["metrics"]["convergence_outstanding_age_ns"] is not None
                                for row in report["runs"]))
            self.assertTrue(all(row["run"]["build"] == BUILD for row in report["runs"]))

    def test_smoke_cases_and_refuse_to_clobber_existing_files(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "toy"
            paths = generate(output, smoke=True)
            self.assertEqual(len(paths), 4)
            for path in paths:
                report = summarize(path.read_text(encoding="utf-8").splitlines())
                self.assertTrue(report["synthetic"])
                self.assertEqual(report["window"]["duration_ns"], 25_000_000_000)
                self.assertEqual(report["recovery"]["disconnect_to_reconnect_ns"],
                                 report["run"]["workload"]["outage_ns"])
                for node, resource in report["resources"].items():
                    self.assertEqual(resource["rx_bytes_delta"],
                                     report["traffic_by_node"][node]["rx"]["wire_bytes"])
                    self.assertEqual(resource["tx_bytes_delta"],
                                     report["traffic_by_node"][node]["tx"]["wire_bytes"])
            with self.assertRaisesRegex(ValueError, "absent or empty"):
                generate(output, smoke=True)
            with self.assertRaisesRegex(ValueError, "repeats must be"):
                generate(Path(directory) / "invalid", repeats=0)
        workload = next(workloads(True))
        self.assertEqual(fixture(workload, 0), fixture(workload, 0))


if __name__ == "__main__":
    unittest.main()
