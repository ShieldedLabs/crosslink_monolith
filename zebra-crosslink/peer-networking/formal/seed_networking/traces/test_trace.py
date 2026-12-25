"""Regression cases for the NET-S001 trace checker. Run with python3 -B -m unittest."""

from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import patch

import check_trace
from check_trace import check, observations


START = "0.000000000 Disconnected\n"


class TraceTests(unittest.TestCase):
    def replay(self, events, violation=None):
        result = check(START + events)
        if violation is None:
            self.assertEqual(result.returncode, 0, result.stdout)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(f"Invariant {violation} is violated", result.stdout)

    def test_inclusive_deadline_and_new_episode(self):
        self.replay(
            "90.000000000 SendFresh\n"
            "180.000000000 OutboundAuthenticated\n"
            "500.000000000 Disconnected\n"
            "590.000000000 InboundAuthenticated\n"
            "800.000000000 End\n"
        )

    def test_silent_tail_in_second_episode(self):
        self.replay(
            "1.000000000 InboundAuthenticated\n"
            "400.000000000 Disconnected\n"
            "490.000000001 End\n",
            "RetryDeadline",
        )

    def test_subsecond_precision_across_intermediate_events(self):
        prefix = (
            "1.750000000 SendFresh\n"
            "3.125000000 Retransmitted\n"
            "31.875000000 DialFailed\n"
            "91.000000000 DialRequested\n"
        )
        self.replay(prefix + "91.750000000 End\n")
        self.replay(prefix + "91.750000001 End\n", "RetryDeadline")

    def test_late_event_cannot_erase_violation(self):
        for event in ("SendFresh", "InboundAuthenticated", "OutboundAuthenticated"):
            with self.subTest(event=event):
                self.replay(
                    f"0.000000000 SendFresh\n90.000000001 {event}\n91.000000000 End\n",
                    "RetryDeadline",
                )

    def test_duplicate_disconnect_cannot_extend_deadline(self):
        self.replay("80.000000000 Disconnected\n100.000000000 End\n", "ValidEpisode")

    def test_spec_catches_incorrect_clock_reset(self):
        # Only change the running clock. The reviewed statement must still reject this trace.
        with tempfile.TemporaryDirectory() as tmp:
            seed = Path(tmp)
            for folder in ("spec", "models", "traces"):
                shutil.copytree(check_trace.HERE.parent / folder, seed / folder)
            clock = seed / "models/DeadlineClock.tla"
            clock.write_text(clock.read_text().replace('"SendFresh"', '"SendFresh", "DialRequested"'))
            with patch.object(check_trace, "HERE", seed / "traces"):
                self.replay("80.000000000 DialRequested\n91.000000000 End\n", "SpecAgreement")

    def test_malformed_traces(self):
        for text in (
            "", START, "0.000000000 End", START + "1.000000000 Unknown\n2.000000000 End",
            START + "2.000000000 SendFresh\n1.000000000 End",
            START + "1.000000000 End\n1.000000000 End",
            START + "90.0000000001 End",
        ):
            with self.subTest(text=text), self.assertRaises(ValueError):
                observations(text)


class NodeTraceTests(unittest.TestCase):
    def test_writer_failure_prefix_cannot_pass(self):
        prefix = "0.000000000 Start\n1.000000000 Queued\n"
        self.assertEqual(observations(prefix + "2.000000000 End\n")[0], "NodeTrace")
        with self.assertRaisesRegex(ValueError, "missing final End"):
            observations(prefix)
        with self.assertRaisesRegex(ValueError, "unterminated End"):
            observations(prefix + "2.000000000 End")

    def replay(self, events, violation=None):
        result = check("0.000000000 Start\n" + events)
        if violation is None:
            self.assertEqual(result.returncode, 0, result.stdout)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn(f"Invariant {violation} is violated", result.stdout)

    def test_shared_queue_and_stale_snapshot(self):
        self.replay(
            "0.000000000 Authenticated\n"
            "1.000000000 Disconnected\n"
            "2.000000000 Selection 1 0\n"
            "2.100000000 Selection 0 1\n"
            "2.200000000 BftRequested\n"
            "2.300000000 Queued\n"
            "2.400000000 BaseRequested\n"
            "91.000000000 HandedOff\n"
            "101.000000000 DialFailed\n"
            "105.000000000 Authenticated\n"
            "300.000000000 End\n"
        )

    def test_mismatched_input_and_output(self):
        for bits in ("0 0", "1 1"):
            with self.subTest(bits=bits):
                self.replay(
                    f"0.000000000 Selection {bits}\n1.000000000 End\n",
                    "SelectionMatchesSnapshot",
                )

    def test_bft_request_does_not_cover_missing_base_request(self):
        self.replay(
            "0.000000000 Selection 0 1\n1.000000000 BftRequested\n2.000000000 End\n",
            "BaseSubmission",
        )

    def test_another_selection_cannot_erase_an_owed_request(self):
        self.replay(
            "0.000000000 Selection 0 1\n1.000000000 Selection 1 0\n2.000000000 End\n",
            "BaseSubmission",
        )

    def test_handoff_needs_a_queue_entry(self):
        self.replay("0.000000000 HandedOff\n1.000000000 End\n", "QueueBeforeHandoff")

    def test_queued_is_not_handed_off(self):
        self.replay(
            "0.000000000 Authenticated\n"
            "1.000000000 Disconnected\n"
            "2.000000000 Queued\n"
            "91.000000001 HandedOff\n"
            "92.000000000 End\n",
            "HandoffDeadline",
        )

    def test_invalid_session_transitions(self):
        live = "1.000000000 Authenticated\n"
        lost = "1.000000000 Disconnected\n"
        for events in (lost, live + live, live + lost + lost):
            with self.subTest(events=events):
                self.replay(events + "2.000000000 End\n", "SessionTransitions")

    def test_cleared_queue_cannot_cover_another_handoff(self):
        for event in ("HandedOff", "DialFailed", "Authenticated"):
            with self.subTest(event=event):
                self.replay(
                    f"0.000000000 Queued\n1.000000000 {event}\n"
                    "2.000000000 HandedOff\n3.000000000 End\n",
                    "QueueBeforeHandoff",
                )

    def test_handoff_clock_counts_silence_and_restarts_after_loss(self):
        trace = (
            "0.000000000 Selection 1 0\n"
            "0.000000000 Authenticated\n"
            "1.250000000 Disconnected\n"
            "2.000000000 Queued\n"
            "91.250000000 HandedOff\n"
            "181.250000000 Authenticated\n"
            "500.750000000 Disconnected\n"
        )
        self.replay(trace + "590.750000000 End\n")
        self.replay(trace + "590.750000001 End\n", "HandoffDeadline")

    def test_missing_selection_hook(self):
        self.replay("1.000000000 End\n", "SelectionCoverage")

    def test_mixed_or_truncated_capture(self):
        for text in (
            START + "1.000000000 HandedOff\n2.000000000 End\n",
            "0.000000000 Start\n1.000000000 SendFresh\n2.000000000 End\n",
            "0.000000000 Start\n1.000000000 Selection\n2.000000000 End\n",
            "0.000000000 Start\n1.000000000 Selection 1 0\n",
        ):
            with self.subTest(text=text), self.assertRaises(ValueError):
                observations(text)
