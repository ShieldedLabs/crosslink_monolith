"""S2 roster replay checks and malformed-trace controls."""

import unittest

from roster import aggregate, replay, roster_rows

A, B, T, U, K, P = (digit * 64 for digit in "123456")
SNAPSHOT = (f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
            f"Applied 1 {U} {B} {B} {U} {B}\n")
ROSTER = (f"BftRoster 3\nBlock {A} 9 {K}:2,{K}:3 {K}:5\nBlock {B} 10 - -\n"
          f"Decision 0 {T} {A} {K}:10 - {K}:10 - {K}:10\n"
          f"Decision 1 {U} {B} - {K}:10 {K}:10 - {K}:10\n")


class RosterTests(unittest.TestCase):
    def test_held_and_empty_snapshots(self):
        result = replay(ROSTER, SNAPSHOT)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(len(roster_rows(ROSTER, SNAPSHOT)), 2)

    def test_empty_snapshot_must_carry_previous_roster(self):
        bad = ROSTER.replace(f"Decision 1 {U} {B} - {K}:10 {K}:10 - {K}:10",
                             f"Decision 1 {U} {B} - {K}:10 - - -")
        result = replay(bad, SNAPSHOT)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedS2Roster is violated", result.stdout)

    def test_wrong_branch_even_if_lookup_and_output_agree(self):
        bad = ROSTER.replace(f"Decision 1 {U} {B} - {K}:10 {K}:10 - {K}:10",
                             f"Block {P} 10 {K}:20 -\nDecision 1 {U} {B} {K}:20 {K}:10 {K}:20 - {K}:20")
        result = replay(bad, SNAPSHOT)
        self.assertEqual(result.returncode, 12, result.stdout)
        self.assertIn("Invariant ObservedS2Roster is violated", result.stdout)

    def test_mixed_stake_excludes_zero(self):
        good = ROSTER.replace(f"Block {B} 10 - -", f"Block {B} 10 {K}:10,{P}:0 -").replace(
            f"Decision 1 {U} {B} -", f"Decision 1 {U} {B} {K}:10,{P}:0")
        self.assertEqual(replay(good, SNAPSHOT).returncode, 0)
        bad = good.rsplit(" ", 3)[0] + f" {K}:10,{P}:0 - {K}:10,{P}:0\n"
        self.assertEqual(replay(bad, SNAPSHOT).returncode, 12)

    def test_zero_power_carries_previous(self):
        good = ROSTER.replace(f"Block {B} 10 - -", f"Block {B} 10 {P}:0 -").replace(
            f"Decision 1 {U} {B} -", f"Decision 1 {U} {B} {P}:0")
        self.assertEqual(replay(good, SNAPSHOT).returncode, 0)
        bad = good.rsplit(" ", 3)[0] + f" {P}:0 - {P}:0\n"
        self.assertEqual(replay(bad, SNAPSHOT).returncode, 12)

    def test_genesis_can_exist_without_authorizing_height_one(self):
        snapshot = f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
        roster = f"BftRoster 3\nBlock {A} 9 {K}:0 -\nDecision 0 {T} {A} {K}:0 - - - -\n"
        self.assertEqual(replay(roster, snapshot).returncode, 0)
        bad = roster.rsplit(" ", 3)[0] + f" {K}:0 - {K}:0\n"
        self.assertEqual(replay(bad, snapshot).returncode, 12)
        with self.assertRaises(ValueError):
            roster_rows(roster + f"Decision 1 {U} {B} - - - - -\n", SNAPSHOT)

    def test_slash_window_on_carried_stakes(self):
        # At H=2 a new exclusion applies even though VR1 carried H=1's stakes.
        def with_rule(start, activation, eligible):
            rule = f"{start}:{activation}:{K}"
            return (f"BftRoster 3\nBlock {A} 9 {K}:10 -\nBlock {B} 10 - -\n"
                    f"Decision 0 {T} {A} {K}:10 - {K}:10 {rule} {K}:10\n"
                    f"Decision 1 {U} {B} - {K}:10 {K}:10 {rule} {eligible}\n")

        for start, activation, expected in [(2, 11, "-"), (2, 10, f"{K}:10"),
                                            (3, 11, f"{K}:10"), (2**64 - 1, 11, f"{K}:10")]:
            with self.subTest(start=start, activation=activation):
                good = with_rule(start, activation, expected)
                self.assertEqual(replay(good, SNAPSHOT).returncode, 0)
                wrong = "-" if expected != "-" else f"{K}:10"
                result = replay(with_rule(start, activation, wrong), SNAPSHOT)
                self.assertEqual(result.returncode, 12, result.stdout)
                self.assertIn("Invariant ObservedS2Roster is violated", result.stdout)

    def test_schedule_and_height_binding(self):
        for bad in (ROSTER.replace(f"Block {B} 10", f"Block {B} -1"),
                    ROSTER + f"Block {B} 11 - -\n",
                    ROSTER.replace(f" - {K}:10\n", f" 2:20:{K} {K}:10\n", 1),
                    ROSTER.replace(f" - {K}:10\n", f" {2**64}:20:{K} {K}:10\n")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                roster_rows(bad, SNAPSHOT)

    def test_block_inputs(self):
        self.assertEqual(aggregate(f"{K}:1,{K}:2", f"{K}:0,{P}:7"), [(K, 3), (P, 7)])
        for bonds, banks in [(f"{K}:{2**64 - 1}", f"{K}:1"), ("-", f"{K}:1,{K}:1")]:
            with self.assertRaises(ValueError):
                aggregate(bonds, banks)
        for bad in (ROSTER.replace(f"Block {B} 10 - -\n", ""),
                    ROSTER + f"Block {B} 10 {K}:1 -\n",
                    ROSTER.replace("BftRoster 3", "BftRoster 1"),
                    ROSTER + "BftRoster 3\n"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                roster_rows(bad, SNAPSHOT)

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
