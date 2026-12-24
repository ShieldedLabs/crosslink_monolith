"""Fixed offline checker resource command; no node or private input."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import local_wallet_resources as local


class LocalWalletResourceTests(unittest.TestCase):
    @unittest.skipUnless(sys.platform == "linux", "requires Linux ru_maxrss units")
    def test_real_authored_checker_with_small_in_memory_pass(self):
        rows = local.fixture_rows()
        self.assertEqual(len(rows), 7)
        result = local.child_measurement(passes=32)
        self.assertEqual(result["checked_responses"], 224)
        self.assertEqual(result["checker_sha256"], local.CHECKER_SHA256)
        self.assertEqual(result["measurement_script_sha256"],
                         local.digest(Path(local.__file__).read_bytes()))
        for key in ("elapsed_monotonic_ns", "cpu_process_ns", "peak_rss_kib"):
            self.assertGreater(result[key], 0)

    def test_refuses_changed_fixture_before_any_measurement(self):
        with tempfile.TemporaryDirectory() as directory:
            changed = Path(directory) / "changed.jsonl"
            changed.write_bytes(local.FIXTURE.read_bytes() + b"\n")
            calls = []
            with patch.object(local, "FIXTURE", changed):
                with self.assertRaisesRegex(ValueError, "pinned authored fixture changed"):
                    local.collect(invoke=lambda: calls.append("unexpected"))
            self.assertEqual(calls, [])

    def test_refuses_changed_checker_before_any_measurement(self):
        with tempfile.TemporaryDirectory() as directory:
            changed = Path(directory) / "changed.py"
            changed.write_bytes(local.CHECKER.read_bytes() + b"\n")
            calls = []
            with patch.object(local, "CHECKER", changed):
                with self.assertRaisesRegex(ValueError, "pinned offline checker changed"):
                    local.collect(invoke=lambda: calls.append("unexpected"))
            self.assertEqual(calls, [])

    def test_warmups_and_repeats_have_separate_samples(self):
        calls = []
        checker_hash = local.digest(local.CHECKER.read_bytes())

        def fake_child():
            calls.append(len(calls))
            n = len(calls)
            return {"elapsed_monotonic_ns": n * 10, "cpu_process_ns": n * 5,
                    "peak_rss_kib": 1024 + n, "checked_responses": local.PASSES * 7,
                    "checker_sha256": checker_hash,
                    "measurement_script_sha256": local.digest(Path(local.__file__).read_bytes())}

        report = local.collect(invoke=fake_child)
        self.assertEqual(len(calls), local.WARMUPS + local.REPEATS)
        self.assertEqual([row["elapsed_monotonic_ns"] for row in report["warmups_excluded_from_summary"]],
                         [10, 20])
        self.assertEqual([row["elapsed_monotonic_ns"] for row in report["measured"]],
                         [30, 40, 50, 60, 70])
        self.assertEqual(report["descriptive_medians"]["elapsed_monotonic_ns"], 50)
        self.assertEqual(report["source"]["fixture_sha256"], local.FIXTURE_SHA256)
        self.assertEqual(report["workload"]["passes_per_process"], 4096)
        self.assertTrue(report["synthetic_input"])
        self.assertIn("not_node_performance", report["evidence_kind"])
        self.assertNotIn("throughput", json.dumps(report))

    def test_incomplete_or_changed_checker_sample_is_rejected(self):
        valid = {"elapsed_monotonic_ns": 10, "cpu_process_ns": 9,
                 "peak_rss_kib": 100, "checked_responses": local.PASSES * 7,
                 "checker_sha256": local.CHECKER_SHA256,
                 "measurement_script_sha256": local.digest(Path(local.__file__).read_bytes())}
        for altered in ({**valid, "checked_responses": 7},
                        {**valid, "checker_sha256": "0" * 64}):
            with self.subTest(altered=altered), self.assertRaisesRegex(ValueError, "source changed or measured workload"):
                local.collect(invoke=lambda: altered)
        with self.assertRaisesRegex(ValueError, "source changed or measured workload"):
            local.collect(invoke=lambda: {**valid, "measurement_script_sha256": "0" * 64})
        with self.assertRaisesRegex(ValueError, "unexpected child measurement fields"):
            local.collect(invoke=lambda: {**valid, "raw_trace": "forbidden"})
        with self.assertRaisesRegex(ValueError, "invalid child clock"):
            local.collect(invoke=lambda: {**valid, "cpu_process_ns": 0})
        with patch.object(local, "source_revision", side_effect=["a" * 40, "b" * 40]):
            with self.assertRaisesRegex(ValueError, "revision changed during measurement"):
                local.collect(invoke=lambda: valid)


if __name__ == "__main__":
    unittest.main()
