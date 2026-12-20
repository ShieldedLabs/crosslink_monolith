"""S2 roster replay checks and malformed-trace controls."""

import unittest

from roster import replay, roster_rows

A, B, T, U, K, P = (digit * 64 for digit in "123456")
SNAPSHOT = (f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
            f"Applied 1 {U} {B} {B} {U} {B}\n")
ROSTER = (f"BftRoster 1\nDecision 0 {T} {A} {K}:10 - {K}:10\n"
          f"Decision 1 {U} {B} - {K}:10 {K}:10\n")


class RosterTests(unittest.TestCase):
    def test_held_and_empty_snapshots(self):
        result = replay(ROSTER, SNAPSHOT)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(len(roster_rows(ROSTER, SNAPSHOT)), 2)

    def test_empty_snapshot_must_carry_previous_roster(self):
        bad = ROSTER.replace(f"Decision 1 {U} {B} - {K}:10 {K}:10",
                             f"Decision 1 {U} {B} - {K}:10 -")
        result = replay(bad, SNAPSHOT)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedS2Roster is violated", result.stdout)

    def test_zero_power_is_not_a_usable_roster(self):
        snapshot = SNAPSHOT + f"Applied 2 {P} {A} {A} {P} {A}\n"
        good = ROSTER + f"Decision 2 {P} {A} {P}:0 {K}:10 {K}:10\n"
        result = replay(good, snapshot)
        self.assertEqual(result.returncode, 0, result.stdout)
        bad = good.replace(f"Decision 2 {P} {A} {P}:0 {K}:10 {K}:10",
                           f"Decision 2 {P} {A} {P}:0 {K}:10 {P}:0")
        result = replay(bad, snapshot)
        self.assertEqual(result.returncode, 12, result.stdout)

    def test_zero_power_genesis_cannot_authorize_height_one(self):
        snapshot = f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
        roster = f"BftRoster 1\nDecision 0 {T} {A} {K}:0 - {K}:0\n"
        result = replay(roster, snapshot)
        self.assertEqual(result.returncode, 12, result.stdout)

    def test_snapshot_binding_and_complete_rows(self):
        for bad in (ROSTER.replace(f"Decision 1 {U} {B}", f"Decision 1 {U} {A}"),
                    ROSTER.rsplit("Decision 1", 1)[0],
                    ROSTER[:-1],
                    ROSTER.replace(f"Decision 1 {U}", f"Decision 2 {U}")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                roster_rows(bad, SNAPSHOT)

    def test_missing_aggregate_only_on_dropped_history(self):
        dropped = SNAPSHOT.replace("Applied", "Dropped")
        unavailable = ROSTER.replace(f"Decision 1 {U} {B} -", f"Decision 1 {U} {B} ?")
        with self.assertRaises(ValueError):
            roster_rows(unavailable, SNAPSHOT)
        self.assertEqual(len(roster_rows(unavailable, dropped)), 2)
        bad = unavailable.replace(f"Decision 1 {U} {B} ? {K}:10 {K}:10",
                                  f"Decision 1 {U} {B} ? {K}:10 -")
        with self.assertRaises(ValueError):
            roster_rows(bad, dropped)


if __name__ == "__main__":
    unittest.main()
