"""Compare matched C2 updates and distinguish C3 conflicts from a failed PoW premise."""

import unittest

from agreement import agreement_rows
from replay import replay

G, H, A, B, X, Y = (f"{i:064x}" for i in range(6))


def capture(snapshot, tip, fin):
    return f"""BftFinality 2 99 2
Boot | {G} - - false false - false false false -
Commit {H} {G} - - | {H} {G} - false false - false false false -
Commit {snapshot} {H} - - | {snapshot} {G} - false false - false false false -
Decision | {snapshot} {G} {snapshot} true true - false false false -
Commit {tip} {snapshot} {snapshot} - | {tip} {fin} {snapshot} true true - false false false -
"""


class HoldingsTests(unittest.TestCase):
    def setUp(self):
        # Same tip X cites H. The latest TFC names A on one node and B on the other.
        prefix = capture(A, X, H).split("Decision")[0]
        prefix += f"Commit {B} {A} - - | {B} {G} - false false - false false false -\n"

        def node(held):
            return (prefix + f"Decision | {B} {G} {held} true true - false false false -\n"
                    + f"Commit {X} {B} {H} - | {X} {H} {held} true true - false false false -\n")

        self.left, self.right = node(A), node(B)

    def test_shared_citation(self):
        result = replay(self.left, "C2", peer=self.right)
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_wrong_marker(self):
        changed = self.right.replace(f"| {X} {H}", f"| {X} {B}")
        result = replay(self.left, "C2", peer=changed)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedC2 is violated", result.stdout)

    def test_unmatched_updates_are_not_evidence(self):
        for invalid in (self.left, self.right.replace("99 2", "99 1"),
                        self.right.replace(f"Commit {X} {B} {H}", f"Commit {X} {B} {A}")):
            result = replay(self.left, "C2", peer=invalid)
            self.assertNotEqual(result.returncode, 0, result.stdout)
            self.assertIn("Assumption", result.stdout)


class AgreementTests(unittest.TestCase):
    def test_different_heights(self):
        result = replay(capture(A, X, H), "C3", peer=capture(B, Y, G))
        self.assertEqual(result.returncode, 0, result.stdout)

    def test_past_conflict_even_when_last_markers_agree(self):
        # A and B appear at different offsets. Comparing equal offsets or
        # only the last markers would miss their conflict.
        left = capture(A, X, A) + f"Commit {B} {H} - - | {X} {H} {A} true true - false false false -\n"
        wait = f"Proposal - - | {B} {G} {B} true true - false false false -\n"
        right = capture(B, Y, B).replace(f"Commit {Y}", wait + f"Commit {Y}")
        right += f"Commit {A} {H} - - | {Y} {H} {B} true true - false false false -\n"
        result = replay(left, "C3", peer=right)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedC3 is violated", result.stdout)

    def test_conflicting_confirmed_prefixes_do_not_pass(self):
        left = capture(A, X, A).replace("99 2", "99 1")
        right = capture(B, Y, B).replace("99 2", "99 1")
        result = replay(left, "C3", peer=right)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn("Assumption", result.stdout)
        self.assertNotIn("Invariant ObservedC3 is violated", result.stdout)

    def test_pairing(self):
        left, right = capture(A, X, H), capture(B, Y, H)
        for invalid in (right.replace("99 2", "99 1"), right.replace(G, X),
                        right.replace(Y, X), right[:-1]):
            with self.assertRaises(ValueError):
                agreement_rows(left, invalid)
        with self.assertRaises(ValueError):
            replay(left, "C3")
