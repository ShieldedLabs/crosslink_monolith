"""Paired writer captures for L4. G is the initial marker."""

import unittest

from replay import batches, replay

G, A, B, C, X = (c * 64 for c in "01234")
FORK = f"""ForkChoice 2
1 Initial 0 {G} 0 {G}
2 Commit 1 {A} {G} 1 {A} 0 {G} {G} | 1 3 1 -
3 Commit 2 {B} {A} 2 {B} 1 {A} {A} | 1 3 1 {A}
4 Commit 3 {C} {B} 3 {C} 2 {B} {B} | 1 3 1 {B}
"""
BFT = f"""BftFinality 2 3 1
Boot | {G} {G} - false false - false false false -
Commit {A} {G} - - | {A} {G} - false false - false false false -
Decision | {A} {G} {A} true true - false false true -
Commit {B} {A} {A} - | {B} {A} {A} true true - false false true -
Decision | {B} {A} {B} true true - false false true -
Commit {C} {B} {B} - | {C} {B} {B} true true - false false true -
"""


class BatchTests(unittest.TestCase):
    def test_sealed_writer_keeps_the_same_batches(self):
        current = FORK.replace("ForkChoice 2", "ForkChoice 4", 1)
        self.assertEqual(batches(current + "End 4\n", BFT), batches(FORK, BFT))
        with self.assertRaisesRegex(ValueError, "completion"):
            batches(current, BFT)

    def test_intermediate_marker_repaired_by_last_block(self):
        result = replay(FORK, "L4", bft=BFT)
        self.assertEqual(result.returncode, 0, result.stdout)
        frozen = FORK.replace(f"1 {A} {A} |", f"0 {G} {A} {G} |")
        history = BFT.replace(f"| {B} {A}", f"| {B} {G}")
        with self.assertRaisesRegex(ValueError, "disagree"):
            batches(frozen, BFT)
        result = replay(frozen, "L4", bft=history)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedL4 is violated", result.stdout)

    def test_no_batch_across_stop_or_losing_block(self):
        stopped = BFT.replace("false false true -\n", f"false true false {A}\n")
        with self.assertRaisesRegex(ValueError, "no consecutive"):
            batches(FORK, stopped)
        side = f"4 Commit 1 {X} {G} 2 {B} 1 {A} | 1 3 1 -\n"
        event = f"Commit {X} {G} - - | {B} {A} {B} true true - false false true -\n"
        runs = batches(FORK.replace("4 Commit", side + "5 Commit"),
                       BFT.replace(f"Commit {C}", event + f"Commit {C}"))
        self.assertEqual([r["markers"] for r in runs], [[G, G, A]])

    def test_switch_is_not_an_extension(self):
        # X replaces B on a sibling branch. Its child alone cannot form a batch.
        switch = FORK.split("4 Commit")[0] + (
            f"4 Commit 2 {X} {A} 2 {X} 1 {A} {A} | 2 3 1 {A}\n"
            f"5 Commit 3 {C} {X} 3 {C} 1 {A} {X} | 1 3 1 {A}\n")
        events = BFT.split(f"Decision | {B}")[0] + (
            f"Commit {X} {A} {A} - | {X} {A} {A} true true - false false true -\n"
            f"Commit {C} {X} {A} - | {C} {A} {A} true true - false false true -\n")
        self.assertEqual([r["chain"] for r in batches(switch, events)], [[G, A, B]])

    def test_missing_evidence_and_invalid_extensions(self):
        for missing in (None, BFT.replace("2 3 1", "2 3 2"), BFT.split(f"Commit {C}")[0]):
            with self.assertRaises(ValueError):
                batches(FORK, missing)
        for cited in (G, "-"):
            with self.assertRaisesRegex(ValueError, "regress"):
                batches(FORK.replace(f"| 1 3 1 {B}", f"| 1 3 1 {cited}"),
                        BFT.replace(f"Commit {C} {B} {B}", f"Commit {C} {B} {cited}"))
