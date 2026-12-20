"""S2 replay controls. Invalid evidence must fail separately from invalid voting behavior."""

import unittest

from roster import aggregate, replay, roster_rows

A, B, T, U, K, P = (digit * 64 for digit in "123456")
SNAPSHOT = (f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
            f"Applied 1 {U} {B} {B} {U} {B}\n")
TEN = f"{K}:10"
GENESIS = f"BftRoster 4\nBlock {A} 9 {K}:2,{K}:3 {K}:5\n"


def decision(h, *, source="-", prior=TEN, chosen=TEN, rule="-", ranked=TEN,
             keys=K, cap=2, active=TEN, voted=TEN):
    tfc, block = (T, A) if h == 0 else (U, B)
    return (f"Decision {h} {tfc} {block} {source} {prior} {chosen} {rule} {ranked} "
            f"{keys} {cap} {active} {voted}\n")


def capture(bonds="-", rule="-", **changes):
    return (GENESIS + decision(0, source=TEN, prior="-", rule=rule, voted="-")
            + f"Block {B} 10 {bonds} -\n" + decision(1, rule=rule, **changes))


class RosterTests(unittest.TestCase):
    def check(self, raw, fault=False, snapshot=SNAPSHOT):
        result = replay(raw, snapshot)
        self.assertEqual(result.returncode, 12 if fault else 0, result.stdout)
        if fault:
            self.assertIn("Invariant ObservedS2Roster is violated", result.stdout)

    def test_empty_snapshot_must_carry_previous_roster(self):
        self.check(capture())
        self.check(capture(chosen="-", ranked="-", keys="-", active="-"), fault=True)

    def test_wrong_branch_even_if_lookup_and_output_agree(self):
        twenty = f"{K}:20"
        raw = capture(source=twenty, chosen=twenty, ranked=twenty, active=twenty)
        self.check(raw.replace(f"Block {B}", f"Block {P} 10 {twenty} -\nBlock {B}"), fault=True)

    def test_mixed_stake_excludes_zero(self):
        mixed = f"{TEN},{P}:0"
        self.check(capture(mixed, source=mixed))
        self.check(capture(mixed, source=mixed, chosen=mixed, keys=f"{K},{P}",
                           ranked=mixed, active=mixed), fault=True)

    def test_zero_power_carries_previous(self):
        zero = f"{P}:0"
        self.check(capture(zero, source=zero))
        self.check(capture(zero, source=zero, chosen=zero, keys=P, ranked=zero, active=zero), fault=True)

    def test_genesis_can_exist_without_authorizing_height_one(self):
        snapshot = SNAPSHOT.split("Applied 1")[0]
        base = f"BftRoster 4\nBlock {A} 9 {K}:0 -\n"
        raw = base + decision(0, source=f"{K}:0", prior="-", chosen="-", ranked="-",
                              keys="-", active="-", voted="-")
        self.check(raw, snapshot=snapshot)
        self.check(base + decision(0, source=f"{K}:0", prior="-", chosen=f"{K}:0", voted="-"),
                   fault=True, snapshot=snapshot)
        self.check(raw + f"Block {B} 10 - -\n" + decision(1, prior="-", chosen="-", ranked="-",
                                                          keys="-", active="-", voted="-"), fault=True)

    def test_slash_window_on_carried_stakes(self):
        for start, activation, expected in [(2, 11, "-"), (2, 10, TEN),
                                            (3, 11, TEN), (2**64 - 1, 11, TEN)]:
            with self.subTest(start=start, activation=activation):
                rule = f"{start}:{activation}:{K}"
                self.check(capture(rule=rule, ranked=expected, active=expected))
                wrong = TEN if expected == "-" else "-"
                self.check(capture(rule=rule, ranked=wrong, active=wrong), fault=True)

    def test_weight_precedes_key_and_unchanged_voting_power(self):
        lower = f"{P}:9"
        mix = f"{TEN},{lower}"
        self.check(capture(mix, source=mix, chosen=mix, ranked=mix, keys=f"{K},{P}", active=mix))
        for wrong in (f"{lower},{TEN}", f"{TEN},{P}:8"):
            self.check(capture(mix, source=mix, chosen=mix, ranked=wrong,
                               keys=f"{K},{P}", active=wrong), fault=True)

    def test_late_engine_sample_belongs_to_its_own_height(self):
        raw = capture(f"{P}:20", source=f"{P}:20", chosen=f"{P}:20", ranked=f"{P}:20",
                      keys=P, active=f"{P}:20")
        self.check(raw + f"Live 1 3 {TEN}\nLive 2 0 {P}:20\n")
        self.check(raw + f"Live 1 3 {P}:20\n", fault=True)
        self.check(capture(voted="-"), fault=True)

    def test_block_inputs(self):
        self.assertEqual(aggregate(f"{K}:1,{K}:2", f"{K}:0,{P}:7"), [(K, 3), (P, 7)])
        for bonds, banks in [(f"{K}:{2**64 - 1}", f"{K}:1"), ("-", f"{K}:1,{K}:1")]:
            with self.assertRaises(ValueError):
                aggregate(bonds, banks)

    def test_malformed_captures(self):
        raw = capture()
        for bad in (raw.replace(f"Block {B} 10 - -\n", ""), raw + f"Block {B} 10 {K}:1 -\n",
                    raw.replace("BftRoster 4", "BftRoster 3"), raw + "BftRoster 4\n",
                    raw.replace(f"Block {B} 10", f"Block {B} -1"), raw + f"Block {B} 11 - -\n",
                    raw.replace(f" - {TEN} {K}", f" 2:20:{K} {TEN} {K}", 1),
                    capture(rule=f"{2**64}:20:{K}"), capture(keys=P), capture(keys=f"{K},{K}"),
                    capture(cap=3), capture(active=f"{TEN},{TEN}"), raw + f"Live 3 1 {TEN}\n",
                    raw.replace(f"Decision 1 {U} {B}", f"Decision 1 {U} {A}"),
                    raw.rsplit("Decision 1", 1)[0], raw[:-1], raw.replace("Decision 1", "Decision 2")):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                roster_rows(bad, SNAPSHOT)

    def test_missing_aggregate_only_on_dropped_history(self):
        dropped = SNAPSHOT.replace("Applied", "Dropped")
        with self.assertRaises(ValueError):
            roster_rows(capture(source="?"), SNAPSHOT)
        self.assertEqual(len(roster_rows(capture(source="?"), dropped)), 2)
        with self.assertRaises(ValueError):
            roster_rows(capture(source="?", chosen="-", keys="-"), dropped)
        with self.assertRaises(ValueError):
            roster_rows(capture(source="?") + f"Live 2 0 {TEN}\n", dropped)


if __name__ == "__main__":
    unittest.main()
