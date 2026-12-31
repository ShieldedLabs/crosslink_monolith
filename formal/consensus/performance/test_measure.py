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

    def test_observed_outage_is_separate_from_declared_workload(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("disconnected", 1), record("reconnected", 4),
                record("converged", 5), record("end", 10)]
        recovery = summarize(rows)["recovery"]
        self.assertEqual(recovery["disconnect_to_reconnect_ns"], 3)
        self.assertIsNone(recovery["disconnect_outstanding_age_ns"])
        self.assertEqual(recovery["safe_voting_outstanding_age_ns"], 6)
        pending = summarize(rows[:2] + [record("end", 10)])["recovery"]
        self.assertIsNone(pending["disconnect_to_reconnect_ns"])
        self.assertEqual(pending["disconnect_outstanding_age_ns"], 9)
        self.assertIsNone(pending["safe_voting_outstanding_age_ns"])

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

    def test_checked_in_resource_fixture_keeps_wire_and_cpu_scopes_separate(self):
        with (HERE / "synthetic_resources.jsonl").open(encoding="utf-8") as stream:
            report = summarize(stream)
        self.assertTrue(report["synthetic"])
        self.assertEqual(report["traffic_totals"]["tx"], {"messages": 2, "wire_bytes": 200})
        self.assertEqual(report["traffic_totals"]["rx"], {"messages": 3, "wire_bytes": 240})
        self.assertEqual(len(report["traffic"]), 5)
        self.assertEqual(report["events"]["traffic"], 5)
        self.assertEqual(report["events"]["operation"], 3)
        self.assertEqual(report["events"]["resource"], 4)
        self.assertEqual(report["traffic_by_node"]["toy-v1"]["tx"]["wire_bytes"], 200)
        self.assertEqual(report["traffic_by_class"]["vote"]["rx"]["wire_bytes"], 200)
        self.assertEqual(report["traffic_by_class"]["proposal"]["rx"]["wire_bytes"], 40)
        self.assertEqual(sum(row["wire_bytes"] for row in report["traffic"]
                             if row["outcome"] == "duplicate"), 100)
        self.assertEqual(sum(row["wire_bytes"] for row in report["traffic"]
                             if row["retry"]), 200)
        self.assertEqual(sum(row["count"] for row in report["operations"]), 4)
        self.assertEqual(sum(row["cpu_ns"] for row in report["operations"]), 39)
        node = report["resources"]["toy-v2"]
        self.assertEqual(node["rx_bytes_delta"], 240)
        self.assertEqual(node["cpu_ns_delta"], 100)
        self.assertEqual(node["sample_span_ns"], 9_000_000_000)
        self.assertEqual(node["window_coverage_fraction"], 0.9)
        self.assertAlmostEqual(node["rx_bytes_per_s_sample_span"], 240 / 9)
        self.assertEqual(node["rss_bytes_peak"], 1100)

    def test_run_metadata_is_explicit_and_validated(self):
        workload = {"roster_size": 3, "arrival_milli_per_s": 1250,
                    "outage_ns": 0, "bandwidth_bytes_per_s": 400,
                    "competing_milli_per_s": 0, "starting_gap_blocks": 0}
        rows = [record("start", 0, synthetic=True, source="test", run_id="toy-0",
                       build="synthetic-generator-v1", repeat=0, workload=workload),
                record("end", 5)]
        self.assertEqual(summarize(rows)["run"]["workload"], workload)
        self.assertIsNone(summarize([record("start", 0, synthetic=True, source="test"),
                                     record("end", 5)])["run"])
        with self.assertRaisesRegex(ValueError, "line 1:.*bandwidth must be positive"):
            summarize([record("start", 0, synthetic=True, source="test", run_id="toy-0",
                              build="synthetic-generator-v1", repeat=0,
                              workload={**workload, "bandwidth_bytes_per_s": 0}),
                       record("end", 5)])
        with self.assertRaisesRegex(ValueError, "line 1:.*documented numeric fields"):
            summarize([record("start", 0, synthetic=True, source="test", run_id="toy-0",
                              build="synthetic-generator-v1", repeat=0, workload={}),
                       record("end", 5)])

    def test_resource_single_sample_has_no_rate(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("resource", 1, node="v", cpu_ns=5, rx_bytes=4,
                       tx_bytes=3, rss_bytes=9), record("end", 5)]
        report = summarize(rows)["resources"]["v"]
        self.assertEqual(report["cpu_ns_delta"], 0)
        self.assertIsNone(report["cpu_ns_per_s_sample_span"])
        self.assertEqual(report["window_coverage_fraction"], 0)

    def test_checked_in_stage_fixture_is_synthetic_and_censored(self):
        with (HERE / "synthetic_stages.jsonl").open(encoding="utf-8") as stream:
            report = summarize(stream)
        self.assertTrue(report["synthetic"])
        self.assertEqual(report["window"]["duration_ns"], 12_000_000_000)
        self.assertEqual(report["stages"]["included_to_finalized"]["terminated_count"], 1)
        self.assertEqual(report["stages"]["included_to_finalized"]["outstanding_count"], 1)
        self.assertEqual(report["block_stages"]["block_seen_to_block_fin"]["observed"]["count"], 1)
        self.assertEqual(report["block_stages"]["block_seen_to_block_fin"]["terminated_count"], 1)
        self.assertEqual(report["tip_gap"]["toy-validator"]["last_blocks"], 2)
        self.assertEqual(report["halted_at_ns"], 10_000_000_000)

    def test_reorg_and_reinclusion_do_not_forge_finality_latency(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("submitted", 1, id="a"), record("included", 2, id="a"),
                record("reorged", 4, id="a"), record("included", 7, id="a"),
                record("end", 10)]
        report = summarize(rows)
        stage = report["stages"]["included_to_finalized"]
        self.assertEqual(stage["observed"]["count"], 0)
        self.assertEqual(stage["terminated_age_ns"]["max_ns"], 2)
        self.assertEqual(stage["outstanding_age_ns"]["max_ns"], 3)
        self.assertEqual(report["stages"]["submitted_to_included"]["observed"]["max_ns"], 1)
        self.assertEqual(report["backlog_at_end"]["awaiting_finality"], 1)
        self.assertEqual(report["backlog_at_end"]["age_at_end_ns"]["awaiting_finality"]["max_ns"], 3)
        self.assertEqual(report["events"]["included"], 2)
        self.assertEqual(report["throughput_per_s"]["finalized"], 0)
        self.assertEqual(summarize(rows[:-1] + [record("finalized", 9, id="a"),
                                             record("end", 10)])["stages"]["included_to_finalized"]["observed"]["max_ns"], 2)

    def test_block_backlogs_reorg_halt_and_tip_gap(self):
        rows = [record("start", 0, synthetic=True, source="test"),
                record("block_seen", 1, id="b1", height=7),
                record("block_decided", 2, id="b1"),
                record("block_seen", 3, id="b2", height=8),
                record("block_reorged", 4, id="b1"),
                record("block_seen", 5, id="b3", height=7),
                record("block_fin", 6, id="b3"),  # replayed without local decision
                record("tip_gap", 7, node="v", gap_blocks=5),
                record("tip_gap", 8, node="v", gap_blocks=2),
                record("halted", 9), record("end", 10)]
        report = summarize(rows)
        self.assertEqual(report["block_stages"]["block_seen_to_block_fin"]["observed"]["max_ns"], 1)
        self.assertEqual(report["block_stages"]["block_seen_to_block_fin"]["terminated_age_ns"]["max_ns"], 3)
        self.assertEqual(report["block_stages"]["block_seen_to_block_fin"]["outstanding_age_ns"]["max_ns"], 7)
        decision = report["block_stages"]["block_seen_to_block_decided"]
        self.assertEqual(decision["terminated_count"], 1)  # fin without a decision
        self.assertEqual(report["backlog_at_end"]["blocks_awaiting_fin"], 1)
        self.assertEqual(report["backlog_at_end"]["blocks_awaiting_decision"], 1)
        self.assertEqual(report["backlog_at_end"]["peak"]["blocks_awaiting_fin"], 2)
        self.assertEqual(report["tip_gap"]["v"], {"samples": 2, "last_blocks": 2, "peak_blocks": 5})
        self.assertEqual(report["halted_at_ns"], 9)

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
            (['{"type":"start","t_ns":0,"synthetic":true,"synthetic":false,"source":"test"}',
              record("end", 1)], "duplicate JSON field synthetic"),
            (['{"type":"start","t_ns":0,"synthetic":true,"source":"test",'
              '"run_id":"toy","build":"toy","repeat":0,"workload":'
              '{"roster_size":3,"roster_size":7}}', record("end", 1)],
             "duplicate JSON field roster_size"),
            ([record("start", 0, synthetic=True, source="test", captured_log="not allowed"),
              record("end", 1)], "unexpected fields in start: captured_log"),
            ([record("start", 0, synthetic=True, source="test"),
              '{"type":"end","t_ns":1,"cpu_ns":NaN}'], "nonfinite JSON value"),
            ([record("start", 0, synthetic=True, source="test"),
              record("end", 1, raw_trace="not allowed")], "unexpected fields in end: raw_trace"),
            ([record("start", 2**64, synthetic=True, source="test"),
              record("end", 2**64 + 1)], "t_ns must be an unsigned 64-bit integer"),
            ([start, record("resource", 1, node="v", cpu_ns=2**64, rx_bytes=0,
                            tx_bytes=0, rss_bytes=0), record("end", 2)],
             "cpu_ns must be an unsigned 64-bit integer"),
            ([start, record("submitted", 1, id="a"),
              record("block_seen", 1, id="b", height=True), record("end", 2)],
             "height must be an unsigned 64-bit integer"),
            ([start, record("end", 0)], "empty observation"),
            ([start, record("end", 2), record("submitted", 3, id="a")], "after end"),
            ([start, record("submitted", 2, id="a"), record("end", 1)], "decreased"),
            ([start, record("included", 1, id="a"), record("end", 2)], "unknown work"),
            ([start, record("submitted", 1, id="a"), record("finalized", 2, id="a"),
              record("end", 3)], "before inclusion"),
            ([start, record("submitted", 1, id="a"), record("reorged", 2, id="a"),
              record("end", 3)], "reorg without inclusion"),
            ([start, record("submitted", 1, id="a"), record("included", 2, id="a"),
              record("included", 3, id="a"), record("end", 4)], "without reorg"),
            ([start, record("block_seen", 1, id="b", height=1),
              record("block_decided", 2, id="b"), record("block_decided", 3, id="b"),
              record("end", 4)], "duplicate or reorged"),
            ([start, record("block_fin", 1, id="b"), record("end", 2)], "unknown block"),
            ([start, record("block_seen", 1, id="b", height=1),
              record("block_fin", 2, id="b"), record("block_reorged", 3, id="b"),
              record("end", 4)], "reorg after fin"),
            ([start, record("block_seen", 1, id="b", height=1),
              record("block_fin", 2, id="b"), record("block_decided", 3, id="b"),
              record("end", 4)], "decision after fin"),
            ([start, record("halted", 1), record("halted", 2), record("end", 3)], "duplicate halt"),
            ([start, record("safe_voting", 1), record("end", 2)], "before reconnected"),
            ([start, record("converged", 1), record("end", 2)], "before reconnected"),
            ([start, record("reconnected", 1), record("disconnected", 2),
              record("end", 3)], "disconnect after reconnect"),
            ([start, record("submitted", 1, id="a"), record("submitted", 2, id="a"),
              record("end", 3)], "duplicate work"),
            ([start, record("traffic", 1, node="v", direction="tx", outcome="accepted",
                            retry=False, wire_bytes=1, payload_bytes=1, **{"class": "vote"}),
              record("end", 2)], "direction/outcome"),
            ([start, record("traffic", 1, node="v", direction="rx", outcome="rejected",
                            retry=1, wire_bytes=1, payload_bytes=1, **{"class": "vote"}),
              record("end", 2)], "retry must be boolean"),
            ([start, record("traffic", 1, node="v", direction="rx", outcome="duplicate",
                            retry=False, wire_bytes=1, payload_bytes=2, **{"class": "vote"}),
              record("end", 2)], "payload exceeds wire"),
            ([start, record("operation", 1, node="v", name="decode", outcome="accepted",
                            cache="miss", count=0, cpu_ns=0), record("end", 2)], "count must be positive"),
            ([start, record("operation", 1, node="v", name="decode", outcome="accepted",
                            cache="unknown", count=1, cpu_ns=0), record("end", 2)], "unknown cache"),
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
