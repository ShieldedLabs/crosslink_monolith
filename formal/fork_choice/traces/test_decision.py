"""A decision is a separate transition even when followed by a legitimate switch."""

import unittest

from decision_contract import decision_contract
from replay import decision_capture, replay


G, A, B, X, T, U, V = (digit * 64 for digit in "0123456")
START = f"ForkChoice 3\n1 Initial 0 {G} -\n"
FIRST = START + f"2 Commit 1 {A} {G} 1 {A} - | 5 1 1 -\n"
SIDE = FIRST + f"3 Commit 1 {X} {G} 1 {A} - | 4 1 1 -\n"
DECIDE = f"4 Decision {T} {X} {A} - {A} -\n"
WIN = f"5 Commit 2 {B} {X} 2 {B} 1 {X} {X} | 3 1 1 {X}\n"


class IndependenceTests(unittest.TestCase):
    def test_new_capture_requires_completion_of_the_mixed_sequence(self):
        complete = SIDE + DECIDE + WIN
        sealed = complete.replace("ForkChoice 3", "ForkChoice 5", 1)
        self.assertEqual(decision_capture(sealed + "End 5\n"), decision_capture(complete))
        for torn in (sealed, sealed + "End 4\n", sealed.replace(DECIDE, "") + "End 5\n"):
            with self.subTest(torn=torn), self.assertRaises(ValueError):
                decision_capture(torn)

    def check_decision(self, text, ok):
        result = replay(text, "Decision")
        self.assertEqual(result.returncode, 0 if ok else 12, result.stdout)
        if not ok:
            self.assertIn("Invariant ObservedDecision is violated", result.stdout)

    def test_later_winning_block_can_change_both(self):
        self.check_decision(SIDE + DECIDE + WIN, True)

    def test_switch_or_initialization_at_decision_fails_even_if_next_block_wins(self):
        for after in (f"{X} -", f"{A} {X}"):
            self.check_decision(SIDE + f"4 Decision {T} {X} {A} - {after}\n" + WIN, False)

    def test_existing_marker_cannot_advance_or_disappear(self):
        prefix = FIRST.replace(f"{A} - |", f"{A} 0 {G} {G} |")
        for marker in (G, A, "-"):
            self.check_decision(prefix + f"3 Decision {T} {A} {A} {G} {A} {marker}\n", marker == G)

    def test_partial_missing_and_inconsistent_observations(self):
        for row in ("", DECIDE[:-1], DECIDE.replace("4 Decision", "5 Decision"),
                    DECIDE.replace(T, "?"), DECIDE.replace(A, X), DECIDE.replace(" - ", " 0 ")):
            with self.subTest(row=row), self.assertRaises(ValueError):
                decision_capture(SIDE + row)

    def test_contract_checks_identity_order_and_coverage(self):
        trace = FIRST.replace(f"{A} - |", f"{A} 0 {G} {G} |")
        log = f" P LOAD_POW (1 - {A}, parent: {G})\n"
        for index, tfc in enumerate((T, U, V), 3):
            trace += f"{index} Decision {tfc} {A} {A} {G} {A} {G}\n"
            log += f" P LOAD_POS ({tfc}, snapshot: {A}, hdrs: [...])\n"
        decision_contract(trace, log, "extension")
        for bad in (log.replace(T, V), log.replace(f"snapshot: {A}", f"snapshot: {G}"),
                    log.rsplit(" P LOAD_POS", 1)[0]):
            with self.assertRaises(ValueError):
                decision_contract(trace, bad, "extension")
        with self.assertRaises(ValueError):
            decision_contract(trace, log, "fork")
