"""Repeat and provenance checks for descriptive, non-production run comparison."""

import json
import tempfile
import unittest
from pathlib import Path

from compare import METRIC_NAMES, compare_files, run_metrics, variation
from measure import summarize


WORKLOAD = {"roster_size": 3, "arrival_milli_per_s": 1000, "outage_ns": 2,
            "bandwidth_bytes_per_s": 400, "competing_milli_per_s": 0,
            "starting_gap_blocks": 1}


def lines(repeat, synthetic=True, converged=True, workload=None, run_id=None):
    start = {"type": "start", "t_ns": 0, "synthetic": synthetic,
             "source": "hand-authored comparison test", "run_id": run_id or f"toy-{repeat}",
             "build": "synthetic-arithmetic-v1", "repeat": repeat,
             "workload": WORKLOAD if workload is None else workload}
    rows = [start, {"type": "reconnected", "t_ns": 1},
            {"type": "block_seen", "t_ns": 2, "id": f"block-{repeat}", "height": 1},
            {"type": "safe_voting", "t_ns": 3 + repeat}]
    if converged:
        rows.append({"type": "converged", "t_ns": 4 + repeat})
    rows.append({"type": "end", "t_ns": 10})
    return "\n".join(json.dumps(row, sort_keys=True) for row in rows) + "\n"


class CompareTests(unittest.TestCase):
    def test_grouping_keeps_censoring_and_variation_visible(self):
        with tempfile.TemporaryDirectory() as temp:
            paths = [Path(temp) / f"toy-{i}.jsonl" for i in range(2)]
            for i, path in enumerate(paths):
                path.write_text(lines(i, converged=i == 0), encoding="utf-8")
            report = compare_files(paths)
        self.assertTrue(report["synthetic"])
        self.assertIn("not Crosslink performance", report["evidence"])
        group = report["groups"][0]
        self.assertEqual(group["repeats"], [0, 1])
        self.assertEqual(group["metrics"]["reconnect_to_safe_voting_ns"]["mean"], 2.5)
        self.assertEqual(group["metrics"]["reconnect_to_convergence_ns"]["runs"], 1)
        self.assertEqual(group["metrics"]["convergence_outstanding_age_ns"]["runs"], 1)
        self.assertEqual(group["stages"]["block_seen_to_block_fin"]["outstanding_total"], 2)
        self.assertEqual(group["no_reconnection_runs"], 0)
        self.assertEqual(set(METRIC_NAMES), set(run_metrics(summarize(lines(0).splitlines()))))
        self.assertEqual(len(report["runs"][0]["input_sha256"]), 64)
        self.assertIsNone(variation([2])["sample_stddev"])

    def test_refuses_duplicate_or_mixed_provenance(self):
        with tempfile.TemporaryDirectory() as temp:
            a, b = Path(temp) / "a.jsonl", Path(temp) / "b.jsonl"
            a.write_text(lines(0), encoding="utf-8")
            b.write_text(lines(0, run_id="other"), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "duplicate repeat"):
                compare_files([a, b])
            b.write_text(lines(1, run_id="toy-0"), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "duplicate run_id"):
                compare_files([a, b])
            b.write_text(lines(1, synthetic=False), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "cannot mix synthetic"):
                compare_files([a, b])
            b.write_text(lines(1, workload={**WORKLOAD, "roster_size": 5}), encoding="utf-8")
            self.assertEqual(len(compare_files([a, b])["groups"]), 2)
            b.write_text('{"type":"start"}\n', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "line 1"):
                compare_files([b])
            b.write_text('{"type":"start","t_ns":0,"synthetic":true,"source":"toy"}\n'
                         '{"type":"end","t_ns":1}\n', encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "run metadata required"):
                compare_files([b])
            with self.assertRaisesRegex(ValueError, "at least one run"):
                compare_files([])


if __name__ == "__main__":
    unittest.main()
