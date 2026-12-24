"""Focused ingestion and arithmetic checks for the local measurement format."""

import json
import unittest
from pathlib import Path

from measure import summarize


HERE = Path(__file__).resolve().parent


def record(kind, t, **fields):
    return json.dumps({"type": kind, "t_ns": t, **fields})


class MeasurementTests(unittest.TestCase):
    def test_synthetic_example(self):
        with (HERE / "synthetic.jsonl").open(encoding="utf-8") as stream:
            report = summarize(stream)
        self.assertTrue(report["synthetic"])
        self.assertEqual(report["window"]["duration_ns"], 10_000_000_000)
        self.assertEqual(report["throughput_per_s"]["submitted"], 0.2)
        self.assertEqual(report["throughput_per_s"]["finalized"], 0.1)
        self.assertEqual(report["stages"]["submitted_to_included"]["observed"]["median_ns"],
                         3_000_000_000)
        self.assertEqual(report["stages"]["submitted_to_included"]["outstanding_count"], 1)
        self.assertEqual(report["stages"]["submitted_to_included"]["outstanding_age_ns"]["max_ns"],
                         8_000_000_000)
        self.assertEqual(report["backlog_at_end"]["awaiting_inclusion"], 1)
        self.assertEqual(report["backlog_at_end"]["awaiting_finality"], 0)
        self.assertEqual(report["backlog_at_end"]["peak"]["awaiting_inclusion"], 2)
        self.assertEqual(report["recovery"]["reconnect_to_safe_voting_ns"], 5_000_000_000)
        self.assertEqual(report["recovery"]["reconnect_to_convergence_ns"], 7_000_000_000)
        self.assertIsNone(report["recovery"]["safe_voting_outstanding_age_ns"])
        node = report["resources"]["validator-1"]
        self.assertEqual((node["cpu_ns_delta"], node["rx_bytes_delta"],
                          node["tx_bytes_delta"], node["rss_bytes_peak"]),
                         (500, 900, 1200, 5000))

    def test_censored_finality_and_missing_recovery(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("submitted", 1, id="a"), record("included", 2, id="a"),
                record("end", 5)]
        report = summarize(rows)
        self.assertEqual(report["stages"]["included_to_finalized"]["outstanding_age_ns"]["max_ns"], 3)
        self.assertEqual(report["backlog_at_end"]["awaiting_finality"], 1)
        self.assertIsNone(report["recovery"]["reconnect_to_safe_voting_ns"])
        self.assertIsNone(report["recovery"]["safe_voting_outstanding_age_ns"])

    def test_recovery_milestones_are_independent_and_censored(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("reconnected", 1), record("converged", 2),
                record("end", 5)]
        report = summarize(rows)
        self.assertEqual(report["recovery"]["reconnect_to_convergence_ns"], 1)
        self.assertIsNone(report["recovery"]["reconnect_to_safe_voting_ns"])
        self.assertEqual(report["recovery"]["safe_voting_outstanding_age_ns"], 4)
        self.assertIsNone(report["recovery"]["convergence_outstanding_age_ns"])
        rows = [record("start", 0, synthetic=True, source="test"),
                record("reconnected", 1), record("safe_voting", 3),
                record("end", 5)]
        self.assertEqual(summarize(rows)["recovery"]["convergence_outstanding_age_ns"], 4)
        rows = [record("start", 0, synthetic=True, source="test"),
                record("reconnected", 1), record("end", 5)]
        self.assertEqual(summarize(rows)["recovery"]["safe_voting_outstanding_age_ns"], 4)
        self.assertEqual(summarize(rows)["recovery"]["convergence_outstanding_age_ns"], 4)

    def test_equal_timestamps_and_notification_after_inclusion(self):
        rows = [record("start", 0, synthetic=False, source="test"),
                record("submitted", 1, id="a"), record("included", 1, id="a"),
                record("notified", 2, id="a"), record("finalized", 2, id="a"),
                record("end", 3)]
        report = summarize(rows)
        self.assertEqual(report["stages"]["submitted_to_included"]["observed"]["min_ns"], 0)
        self.assertEqual(report["stages"]["submitted_to_notified"]["observed"]["min_ns"], 1)
        self.assertEqual(report["backlog_at_end"]["awaiting_finality"], 0)

    def test_rejects_invalid_records_with_line(self):
        start = record("start", 0, synthetic=True, source="test")
        cases = [
            ([record("start", 0, synthetic=1, source="test"), record("end", 1)],
             "synthetic boolean"),
            ([start, record("end", 0)], "empty observation"),
            ([start, record("end", 2), record("submitted", 3, id="a")], "after end"),
            ([start, record("submitted", 2, id="a"), record("end", 1)], "decreased"),
            ([start, record("included", 1, id="a"), record("end", 2)], "unknown work"),
            ([start, record("submitted", 1, id="a"), record("finalized", 2, id="a"),
              record("end", 3)], "before inclusion"),
            ([start, record("safe_voting", 1), record("end", 2)], "before reconnected"),
            ([start, record("converged", 1), record("end", 2)], "before reconnected"),
            ([start, record("submitted", 1, id="a"), record("submitted", 2, id="a"),
              record("end", 3)], "duplicate work"),
            ([start, record("resource", 1, node="v", cpu_ns=2, rx_bytes=2,
                            tx_bytes=2, rss_bytes=2),
              record("resource", 2, node="v", cpu_ns=1, rx_bytes=2,
                     tx_bytes=2, rss_bytes=2), record("end", 3)], "counter decreased"),
        ]
        for rows, message in cases:
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, r"line \d+: .*" + message):
                summarize(rows)

    def test_missing_end(self):
        with self.assertRaisesRegex(ValueError, "missing end record"):
            summarize([record("start", 0, synthetic=True, source="test")])


if __name__ == "__main__":
    unittest.main()
