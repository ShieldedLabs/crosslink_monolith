"""Reject incomplete or mismatched evidence before invoking TLC."""

from dataclasses import replace
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from check import check_aggregates
import check
from checks import tla
from traces.actions import after_burn_pools, ledger_rows
from traces.ledger import Balance, Bond, Ledger, Block
from traces.rewards import allocate, reward_row, wide

G, A, B, K, F, T = (x * 64 for x in "123456")
TAIL = "- - false false 1:1 false false false -"
WRITER = (f"BftFinality 2 99 3\nBoot | {G} - - false false - false false false -\n"
          f"Commit {A} {G} - 1:1 | {A} {TAIL}\n")
ROSTER = f"BftRoster 4\nBlock {A} 1 {F}:19 {F}:1\n"
ACTION = f"Action {A} {G} 1 1 {T} Create {K} - {F} 10 - unread true\n"
TRACE = ("Staking 2\nRules 10 3 4 1 0 1 -\n"
         f"Begin {A} {G} 1 - 1:{T} - - 0:0:0\n" + ACTION
         + f"Actions {A} 20 0 10 {K}:10:{F}:1:1:{T}:A {F}:0 10:0:0\n"
         f"Issue {A} 10\nRewards {A} {K}:19:{F}:1:1:{T}:A {F}:1 19:0:1\n")


class LedgerTests(unittest.TestCase):
    def test_long_reward_budget_preserves_complete_input_and_expected_verdict(self):
        for module, count, seconds in (("Rewards", 999, 180), ("Rewards", 1000, 300),
                                       ("Rewards", 1410, 300), ("Withdrawal", 1410, 180)):
            for fault in (False, True):
                with self.subTest(module=module, count=count, fault=fault):
                    rows = [{"value": i} for i in range(count)]
                    result = SimpleNamespace()
                    with patch.object(check, "tlc", return_value=result) as run, \
                            patch.object(check, "expect") as expect:
                        check.replay(module, rows, "complete replay", fault=fault)
                    self.assertEqual(run.call_args.kwargs["records"], list(map(tla, rows)))
                    self.assertEqual(run.call_args.kwargs["timeout"], seconds)
                    expect.assert_called_once_with(result, "complete replay", states=count,
                                                   violation=f"Observed{module}" if fault else None)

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

    def test_conversion_predecessor_is_reconstructed_from_branch_history(self):
        ledger = Ledger(TRACE, WRITER)
        action = ledger.blocks[A].actions[0]
        ledger.blocks[A].actions[0] = replace(action, kind="ConvertFinalizerReward",
                                             conversion=("0" * 64, B, True))
        with self.assertRaisesRegex(ValueError, "branch history"):
            ledger_rows(ledger)

    def test_conversion_requires_bound_authorization_observation(self):
        lines = TRACE.splitlines()
        begin = next(line for line in lines if line.startswith("Begin "))
        rest = lines[lines.index(begin) + 1:]
        rest[0] = rest[0].replace(" Create ", " ConvertFinalizerReward ")
        authorization = f"Conversion {A} {T} {'0' * 64} {'0' * 64} true"
        def read(rows):
            block = Block.begin(begin.split()[1:])
            block.observe(iter(rows))
            return block
        block = read([authorization, *rest])
        self.assertEqual(block.actions[0].conversion, ("0" * 64, "0" * 64, True))
        for rows in (rest, [authorization.replace(T, B), *rest],
                     [authorization.replace("true", "unknown"), *rest],
                     [authorization, authorization, *rest],
                     [authorization, *lines[lines.index(begin) + 1:]]):
            with self.subTest(rows=rows[:2]), self.assertRaises(ValueError):
                read(rows)

    def test_framing(self):
        for broken in (TRACE[:-1], TRACE.replace("Staking 2", "Staking 1"), TRACE.split("Rewards")[0],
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

    def test_slash_commit_moves_pools_after_the_rewards_probe(self):
        # Rewards observes the activation block before record_slash_burns moves
        # its burned value to NSM. Its child begins after that move.
        writer = (WRITER + f"Commit {B} {A} - - | {B} {TAIL}\n"
                  + f"Commit {T} {B} - - | {T} {TAIL}\n")
        active = f"{K}:10:{F}:1:1:{T}:A"
        paid = f"{K}:19:{F}:1:1:{T}:A"
        burned = "-"
        begin = f"Begin {A} {G} 1 - 1:{T} - - 0:0:0\n"
        first = (f"Action {A} {G} 1 1 {T} Create {K} - {F} 10 - unread true\n"
                 f"Actions {A} 20 0 10 {active} {F}:0 10:0:0\n"
                 f"Issue {A} 10\nRewards {A} {paid} {F}:1 19:0:1\n")

        def block(hash, parent, status, pools):
            return (f"Begin {hash} {parent} {2 if hash == B else 3} - - {status} {F}:0 {pools}\n"
                    f"Actions {hash} 20 0 10 {status} {F}:0 {pools}\n"
                    f"Issue {hash} 0\nRewards {hash} {status} {F}:0 {pools}\n")

        activation = block(B, A, burned, "19:0:1")
        child = block(T, B, burned, "0:0:0")
        trace = (f"Staking 2\nRules 10 3 4 1 0 1 2:{F}\n" + begin + first
                 + activation + child)
        ledger = Ledger(trace, writer)
        self.assertEqual(len(ledger_rows(ledger)[1]), 1)
        for wrong in (block(T, B, burned, "1:0:0"),
                      block(T, B, burned, "0:0:1"),
                      block(T, B, paid, "0:0:0"),
                      block(T, B, paid.replace(":19:", ":18:"), "0:0:0")):
            with self.subTest(wrong=wrong.splitlines()[0][-80:]), self.assertRaises(ValueError):
                ledger_rows(Ledger(trace.replace(child, wrong), writer))
        # The slash probe must itself supply the exact burn; a child cannot
        # make up a missing transfer, metadata change or untouched bank.
        for wrong in (activation.replace(f"{F}:0", f"{F}:1"),
                      block(B, A, paid.replace(":19:", ":18:"), "19:0:1"),
                      activation.replace("19:0:1", "18:0:1")):
            with self.subTest(activation=wrong.splitlines()[0][-80:]), self.assertRaises(ValueError):
                ledger_rows(Ledger(trace.replace(activation, wrong), writer))

    def test_slash_commit_requires_observed_unbonding_and_bank_values(self):
        original = Bond(7, F, 1, 1, T, "U2")
        parent = Balance({K: original}, {F: 5}, (0, 7, 5))
        before = Balance({}, {F: 0}, parent.pools)
        b = SimpleNamespace(hash=B, before=before, paid=Balance(before.bonds, before.banks, parent.pools))
        self.assertEqual(after_burn_pools(parent, b, {F}), (0, 0, 0))
        for wrong in (Balance(before.bonds, {}, parent.pools),
                      Balance(before.bonds, {F: 0}, (0, 6, 5))):
            with self.subTest(wrong=wrong), self.assertRaises(ValueError):
                after_burn_pools(parent, SimpleNamespace(hash=B, before=wrong, paid=b.paid), {F})
        with self.assertRaises(ValueError):
            after_burn_pools(parent, SimpleNamespace(hash=B, before=before, paid=None), {F})

    def test_serialization(self):
        for invalid in (2**31, -1, 'x" |-> FALSE', {"malformed[]": 1}):
            with self.assertRaises(ValueError):
                tla(invalid)
