"""L3 must reject an absent marker at the boundary, even if it appears later."""

import unittest

from contract import activation_contract
from replay import replay, transitions

G, A, B, C, D, E, X = [digit * 64 for digit in "0123456"]
HEIGHTS = (1, 3)
GENESIS = f"ForkChoice 2\n1 Initial 0 {G} -\n"
FIRST = f"2 Commit 1 {A} {G} 1 {A} - | 1 1 1 -\n"
SECOND = f"3 Commit 2 {B} {A} 2 {B} - | 1 1 1 -\n"
PREFIX = GENESIS + FIRST + SECOND
ACTIVATE = f"4 Commit 3 {C} {B} 3 {C} 1 {A} {B} {A} | 1 1 1 -\n"
REORG = f"5 Commit 3 {D} {B} 3 {D} 1 {A} {B} | 2 1 1 -\n"
GOOD = PREFIX + ACTIVATE
MISSING = PREFIX + f"4 Commit 3 {C} {B} 3 {C} - | 1 1 1 -\n"


class ActivationTests(unittest.TestCase):
    def check_l3(self, trace, ok):
        result = replay(trace, "L3", activation=HEIGHTS)
        self.assertEqual(result.returncode, 0 if ok else 12, result.stdout)
        if not ok:
            self.assertIn("Invariant ObservedL3 is violated.", result.stdout)

    def test_activate_without_pointer_and_keep_marker_on_reorg(self):
        trace = GOOD + REORG + f"6 Commit 4 {E} {D} 4 {E} 1 {A} {D} | 1 1 1 -\n"
        self.check_l3(trace, True)

    def test_missing_even_if_later_repaired(self):
        self.check_l3(MISSING, False)
        self.check_l3(MISSING + f"5 Commit 4 {E} {C} 4 {E} 1 {A} {C} {B} {A} | 1 1 1 -\n", False)

    def test_early_and_wrong_branch(self):
        self.check_l3(GOOD.replace(f"2 {B} - |", f"2 {B} 1 {A} {A} |"), False)
        # A sibling of the right height must fail even though the ancestor links are correct.
        self.check_l3(GOOD.replace(f"1 {A} {B} {A} |", f"1 {X} {B} {A} |"), False)

    def test_losing_branch_and_l1_handoff(self):
        losing = f"5 Commit 1 {X} {G} 3 {C} 1 {A} | 1 1 1 -\n"
        advance = f"6 Commit 4 {E} {C} 4 {E} 2 {B} {C} | 1 1 1 {B}\n"
        rows = transitions(GOOD + losing + advance, "L3", HEIGHTS)
        self.assertEqual(len(rows), 5)
        self.assertEqual(rows[-1]["atH1"], A)
        self.check_l3(GOOD + losing + advance, True)

    def test_incomplete_or_invalid_inputs(self):
        for text, heights in [(PREFIX, HEIGHTS), (GOOD, None), (GOOD, (3, 1)),
                              (GOOD, (2, 3)), (GOOD[:-1], HEIGHTS),
                              (GOOD.replace("1 1 1 -", f"1 1 1 {G}"), HEIGHTS)]:
            with self.subTest(heights=heights), self.assertRaises(ValueError):
                transitions(text, "L3", heights)

    def test_harness_supplies_heights_and_edges(self):
        log = " P SET_PARAMS (1 FromChain { staking_height: 0, roster_height: 1, activation_height: 3 }, roster 4)\n"
        for i, (block, parent) in enumerate([(A, G), (B, A), (C, B)], 1):
            log += f" P LOAD_POW ({i} - {block}, parent: {parent})\n"
        self.assertEqual(activation_contract(GOOD, log), HEIGHTS)
        for bad in (log.replace("FromChain", "Supplied"), log.replace(B, X),
                    log.replace("activation_height: 3", "activation_height: 4")):
            with self.assertRaises(ValueError):
                activation_contract(GOOD, bad)
