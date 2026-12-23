"""Reject incomplete or mismatched evidence before invoking TLC."""

from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check import check_aggregates
from checks import tla
from traces.actions import ledger_rows
from traces.ledger import Ledger
from traces.rewards import allocate, reward_row, wide

G, A, B, K, F, T = (x * 64 for x in "123456")
TAIL = "- - false false 1:1 false false false -"
WRITER = (f"BftFinality 2 99 3\nBoot | {G} - - false false - false false false -\n"
          f"Commit {A} {G} - 1:1 | {A} {TAIL}\n")
ROSTER = f"BftRoster 4\nBlock {A} 1 {F}:19 {F}:1\n"
ACTION = f"Action {A} {G} 1 1 {T} Create {K} - {F} 10 - unread true\n"
TRACE = ("Staking 1\nRules 10 3 4 1 0 1 -\n"
         f"Begin {A} {G} 1 - 1:{T} - - 0:0:0\n" + ACTION
         + f"Actions {A} 20 0 10 {K}:10:{F}:1:1:-:A {F}:0 10:0:0\n"
         f"Issue {A} 10\nRewards {A} {K}:19:{F}:1:1:-:A {F}:1 19:0:1\n")


class LedgerTests(unittest.TestCase):
    def test_join(self):
        ledger = Ledger(TRACE, WRITER)
        rows, burns = ledger_rows(ledger)
        self.assertEqual(len(rows), 1)
        self.assertFalse(burns)
        self.assertEqual(rows[0]["bond"]["state"], "Missing")
        actual = reward_row(ledger.blocks[A], ledger.rules)
        self.assertEqual(actual["distribution"]["paid"], [wide(9), wide(0)])
        self.assertEqual(actual["commission"]["paid"], [wide(1)])
        check_aggregates(ledger, ROSTER)

    def test_hot_key_publication_preserves_staking_balances(self):
        hot_key = f"Action {A} {G} 1 2 {B} PublishHotKey {F} - {F} 0 - unread true\n"
        trace = (TRACE.replace(f"1:{T} - -", f"1:{T},2:{B} - -")
                 .replace(f"Actions {A}", hot_key + f"Actions {A}"))
        ledger = Ledger(trace, WRITER)
        rows, burns = ledger_rows(ledger)
        self.assertEqual(len(rows), 1)
        self.assertFalse(burns)
        self.assertEqual([a.kind for a in ledger.blocks[A].actions], ["Create", "PublishHotKey"])
        with self.assertRaises(ValueError):
            ledger_rows(Ledger(trace.replace(" 0 - unread true", " 1 - unread true"), WRITER))

    def test_framing(self):
        for broken in (TRACE[:-1], TRACE.replace("Staking 1", "Staking 2"), TRACE.split("Rewards")[0],
                       TRACE.replace(ACTION, ""), TRACE.replace(ACTION, ACTION * 2),
                       TRACE.replace(f"Issue {A}", f"Issue {B}"), TRACE.replace(f"1:{T}", f"0:{T}"),
                       TRACE.replace(" - unread true", " - unread false"),
                       TRACE.replace(" - unread true", " - unread maybe"),
                       TRACE.replace(" - 1:", f" {B} 1:"), TRACE.replace("19:0:1", f"{2**64}:0:1")):
            with self.subTest(change=broken[-90:]), self.assertRaises(ValueError):
                Ledger(broken, WRITER)

    def test_wrong_ancestry(self):
        for writer in (WRITER.split("Commit")[0], WRITER.replace(f"Commit {A}", f"Commit {B}"),
                       WRITER.replace(f"Commit {A} {G}", f"Commit {A} {B}")):
            with self.assertRaises(ValueError):
                Ledger(TRACE, writer)

    def test_semantic_checks(self):
        for broken in (TRACE.replace("10:0:0", "11:0:0"), TRACE.replace("0:0:0", "0:0:1"),
                       TRACE.replace(f":10:{F}", f":11:{F}")):
            with self.assertRaises(ValueError):
                ledger_rows(Ledger(broken, WRITER))
        ledger = Ledger(TRACE.replace(f":19:{F}", f":19:{K}").replace(f"{F}:1 19", f"{K}:1 19"), WRITER)
        with self.assertRaises(ValueError):
            reward_row(ledger.blocks[A], ledger.rules)

    def test_snapshot_match(self):
        ledger = Ledger(TRACE, WRITER)
        for roster in (ROSTER.replace(":19", ":10"), ROSTER.replace(A, B), ROSTER.split("Block")[0],
                       ROSTER.replace(f"{F}:1\n", "-\n"), ROSTER + f"Block {A} 1 {F}:20 -\n"):
            with self.assertRaises(ValueError):
                check_aggregates(ledger, roster)

    def test_amounts_and_remainders(self):
        self.assertEqual(allocate(5, [2, 2], False)["paid"], [3, 2])
        self.assertEqual(allocate(5, [2, 2], True)["paid"], [2, 3])
        self.assertEqual(allocate(7, [0], True)["paid"], [0])
        self.assertEqual(wide(10**16), [0, 0, 0, 0, 1])
        for n in (-1, 2**64):
            with self.assertRaises(ValueError):
                wide(n)

    def test_serialization(self):
        for invalid in (2**31, -1, 'x" |-> FALSE', {"malformed[]": 1}):
            with self.assertRaises(ValueError):
                tla(invalid)
