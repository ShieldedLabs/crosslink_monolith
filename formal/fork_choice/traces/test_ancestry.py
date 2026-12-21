"""A fork in each tree. A sibling can have the same height and even the same snapshot."""

import unittest

from ancestry import ancestry_rows
from replay import replay

G, A, B, X, H, J, K, L, M, N = (f"{i:064x}" for i in range(10))
BASE = f"""Ancestry 1
Gate {A} {G} - - Accept
Commit {A} {G} -
Gate {B} {G} - - Accept
Commit {B} {G} -
Gate {X} {B} - - Accept
Commit {X} {B} -
Check {H} - {G} Accept
Decide {H} - {G}
Check {J} {H} {G} Accept
Decide {J} {H} {G}
Check {K} {J} {A} Accept
Decide {K} {J} {A}
"""


class AncestryTests(unittest.TestCase):
    def check(self, text, rule, valid):
        result = replay(text, rule)
        self.assertEqual(result.returncode, 0 if valid else 12, result.stdout)
        if not valid:
            self.assertIn(f"Invariant Observed{rule} is violated", result.stdout)

    def test_c1(self):
        # Supply both paths to replay, even though the current node stores just one.
        fork = BASE + f"""Check {L} {J} {A} Accept
Decide {L} {J} {A}
Gate {M} {A} - {K} Accept
Commit {M} {A} {K}
"""
        for target in (K, L, J, "-", X):
            with self.subTest(target=target):
                self.check(fork + f"Gate {N} {M} {K} {target} Accept\n", "C1", target == K)

    def test_c4(self):
        self.check(BASE, "C4", True)
        for snap in (A, G, X):
            with self.subTest(snapshot=snap):
                self.check(BASE + f"Check {L} {K} {snap} Accept\n", "C4", False)

    def test_incomplete(self):
        for text in (BASE[:-1], BASE.replace(f"Check {K}", f"Check {L}"),
                     BASE.replace("Accept", "Defer"), BASE.replace("Accept", "Typo"),
                     BASE.replace(f"Commit {X} {B}", f"Commit {X} {A}")):
            with self.subTest(text=text), self.assertRaises(ValueError):
                ancestry_rows(text, "C4")
