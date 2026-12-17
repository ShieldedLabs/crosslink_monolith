"""Contract and replay regressions, including deliberate corruptions."""

import unittest

from contract import contract
from replay import observations, replay


G, A, B, X, Y = (c * 64 for c in "01234")
START = f"FC-S001 1\n1 Initial 0 {G} -\n"
PREFIX = START + f"2 Commit 1 {A} {G} 1 {A} -\n3 Commit 2 {B} {A} 2 {B} 1 {A} {A}\n"
SIDE = PREFIX + f"4 Commit 1 {X} {G} 2 {B} 1 {A}\n"


class WriterTests(unittest.TestCase):
    def test_extension_and_equality(self):
        text = SIDE + f"5 Commit 3 {Y} {B} 3 {Y} 3 {Y}\n"
        rows, skipped = observations(text)
        self.assertEqual(skipped, 2)
        self.assertEqual(rows, [(3, [A, B], A), (4, [A, B], A), (5, [Y], Y)])
        result = replay(text)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_displaced_ancestor_even_if_later_repaired(self):
        bad = SIDE + f"5 Commit 2 {Y} {X} 2 {Y} 1 {A} {X}\n"
        result = replay(bad + f"6 Commit 1 {X} {G} 2 {B} 1 {A} {A}\n")
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedF1 is violated.", result.stdout)
        self.assertIn("row = 3", result.stdout)

    def test_losing_branch_marker(self):
        result = replay(PREFIX + f"4 Commit 1 {X} {G} 2 {B} 1 {X}\n")
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedF1 is violated.", result.stdout)

    def test_restored_state(self):
        rows, skipped = observations(f"FC-S001 1\n1 Initial 2 {B} 0 {G} {A} {G}\n")
        self.assertEqual(rows, [(1, [G, A, B], G)])
        self.assertEqual(skipped, 0)

    def test_incomplete_or_inconsistent_evidence(self):
        for text in (START, PREFIX[:-1], PREFIX.replace("3 Commit", "4 Commit"),
                     f"FC-S001 1\n1 Initial 2 {B} 0 {G} {A}\n",
                     PREFIX + f"4 Commit 2 {B} {X} 2 {B} 1 {A}\n",
                     PREFIX + f"4 Commit 1 {X} {G} 2 {B} -\n",
                     PREFIX.replace(A, 'bad"hash'), PREFIX.replace(f"2 {B}", f"1 {B}")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                observations(text)

    def test_contract_rejects_missing_hook_and_wrong_terminal_hash(self):
        log = (f" P  LOAD_POW (1 - {A}, parent: {G})\n"
               f" P  LOAD_POW (2 - {B}, parent: {A})\n"
               f" P  EXPECT_POW_TIP ({B})\n P  EXPECT_FINALIZED_TIP ({A})\n")
        contract(PREFIX, log)
        with self.assertRaises(ValueError):
            contract(PREFIX.replace(f"2 Commit 1 {A} {G} 1 {A} -\n", ""), log)
        with self.assertRaises(ValueError):
            contract(PREFIX.replace(f"1 {A} {A}\n", f"1 {X} {A}\n"), log)
