"""Authored WL1/2 call windows and independent fault controls."""

import json
from pathlib import Path
import unittest

from trace_check import check_trace


FIXTURE = Path(__file__).with_name("authored_calls.jsonl")


def rows():
    with FIXTURE.open(encoding="utf-8") as source:
        return [json.loads(line) for line in source]


class ResponseChecks(unittest.TestCase):
    def test_authored_block_and_transaction_calls(self):
        calls = rows()
        self.assertEqual(check_trace(calls), 7)
        self.assertEqual([r["reply"]["status"] for r in calls],
                         ["Confirmed", "Confirmed", "NoBlock", "Final",
                          "Final", "OffBest", "NoBlock"])

    def test_rejects_fields_combined_across_reorg(self):
        calls = rows()
        row = {**calls[1], "during": calls[4]["during"]}
        # T occurs in A in the first view and in B in the second.
        for field, value in (("tip", "D"), ("fin", "B"), ("block", "B"),
                             ("status", "Final"), ("depth", 1)):
            bad = {**row, "reply": {**row["reply"], field: value}}
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, "no coherent"):
                check_trace([bad])

    def test_rejects_nonfinality_preserving_reorg(self):
        row = rows()[4]
        old, new = row["during"]
        bad_old = {**old, "fin": "A"}
        with self.assertRaisesRegex(ValueError, "final marker regressed"):
            check_trace([{**row, "during": [bad_old, new]}])
        bad_new = {**new, "fin": "-"}
        with self.assertRaisesRegex(ValueError, "final marker regressed"):
            check_trace([{**row, "during": [old, bad_new]}])
        first = rows()[0]
        finalized_a = {**first, "during": [{**old, "fin": "A"}],
                       "reply": {**first["reply"], "fin": "A", "status": "Final"}}
        with self.assertRaisesRegex(ValueError, "final marker regressed"):
            check_trace([finalized_a, rows()[5]])
        # Retaining A's ID with a different parent also breaks its final prefix.
        moved_a = {**new, "best": ["G", "B", "A", "D"], "fin": "A",
                   "txs": {"T": ["A"], "U": [], "M": []}}
        with self.assertRaisesRegex(ValueError, "final marker regressed"):
            check_trace([{**row, "during": [bad_old, moved_a]}])

    def test_multiple_occurrences_in_one_view(self):
        row = rows()[1]
        view = row["during"][0]
        multi = {**view, "txs": {**view["txs"], "T": ["G", "A"]}}
        for block, status, depth in (("G", "Final", 3), ("A", "Confirmed", 2)):
            reply = {**row["reply"], "block": block, "status": status, "depth": depth}
            self.assertEqual(check_trace([{**row, "during": [multi], "reply": reply}]), 1)

    def test_rejects_wrong_evidence_and_types(self):
        row = rows()[4]
        old, new = row["during"]
        cases = [
            {**row, "during": []},
            {**row, "during": [{**old, "fin": "B"}]},
            {**row, "during": [{**old, "txs": {"T": ["B"]}}, new]},
            {**row, "query": {"kind": "tx", "id": "unknown"}},
            {**row, "query": {"kind": "tx", "id": "T", "occurrences": ["A"]}},
            {**row, "reply": {**row["reply"], "depth": True}},
            {**row, "reply": {**row["reply"], "status": True}},
            {**row, "reply": {"tip": "C"}},
        ]
        for bad in cases:
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                check_trace([bad])
        with self.assertRaisesRegex(ValueError, "empty trace"):
            check_trace([])


if __name__ == "__main__":
    unittest.main()
