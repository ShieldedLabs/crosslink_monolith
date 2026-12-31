"""Controls for independently sampled roster and staking results."""

import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest

from consensus_probe_audit import attempts, capture, check_roster, check_staking, check_withdrawal_deadline
from hot_key_roster_audit import check_installed, check_live_boundary


G, A, B, R, T, BOND, FIRST, SECOND, THIRD, FOURTH, LATE = (f"{n:064x}" for n in range(11))


def read(index, kind, message, *, accepted=True):
    return dict(index=index, kind=kind, message=message, accepted=accepted)


class ProbeAuditTests(unittest.TestCase):
    def test_attempts_bind_rejected_and_committed_blocks(self):
        ledger = SimpleNamespace(
            paths={G: [G]},
            blocks={A: SimpleNamespace(parent=G, height=1), R: SimpleNamespace(parent=A, height=2),
                    B: SimpleNamespace(parent=A, height=2)},
            commits={A: {"best": [G, A]}, B: {"best": [G, A, B]}},
        )
        witnesses = [(read(0, "LOAD_POW", ""), f"LOAD_POW (1 - {A}, parent: {G})"),
                     (read(1, "LOAD_POW", "", accepted=False), f"LOAD_POW (2 - {R}, parent: {A}) [ SHOULD_FAIL ]"),
                     (read(2, "LOAD_POW", ""), f"LOAD_POW (2 - {B}, parent: {A})")]
        self.assertEqual(attempts(ledger, witnesses), {0: A, 1: A, 2: B})
        with self.assertRaisesRegex(ValueError, "missing, duplicated or reordered"):
            attempts(ledger, [witnesses[0], witnesses[2]])
        with self.assertRaisesRegex(ValueError, "harness verdict"):
            attempts(ledger, [witnesses[0], (read(1, "LOAD_POW", ""), witnesses[1][1]), witnesses[2]])

    def test_roster_requires_live_probes_and_independent_engine_views(self):
        incumbents = [(FIRST, 1), (SECOND, 2), (THIRD, 3), (FOURTH, 4)]
        def encode(rows):
            return ",".join(f"{key}:{power}" for key, power in rows)
        stake = encode(incumbents)
        ranked = encode(reversed(incumbents))
        active = encode(reversed(incumbents[-2:]))
        keys = ",".join(key for key, _ in incumbents)
        live = f"Live 1 0 {active}\n"
        initial = f"Block {A} 1 {stake} -\n"
        decision = f"Decision 0 {T} {A} {stake} - {stake} - {ranked} {keys} 2 {active} -\n"
        advanced = f"Block {B} 2 {stake},{LATE}:5 -\n"
        raw = "BftRoster 4\n" + initial + decision + live + advanced + live
        snapshot = f"BftSnapshot 1\nApplied 0 {T} {A} {A} {T} {A}\n"
        ledger = SimpleNamespace(
            commits={A: {}, B: {}}, paths={B: [G, A, B]},
            blocks={
                block: SimpleNamespace(height=index, paid=SimpleNamespace(
                    bonds={key: SimpleNamespace(target=key, value=power, status="A") for key, power in stakes},
                    banks={}))
                for index, block, stakes in [(1, A, incumbents), (2, B, [*incumbents, (LATE, 5)])]
            },
        )
        boot = "SET_PARAMS (3 FromChain { activation_height: 0, roster_offset: 1, finality_offset: 1 }, roster 2)"
        step = f"BFT step: expected 1.0 step 255, the engine is at 1.0 Prevote; installed roster {active}"
        witnesses = [(read(0, "SET_PARAMS", ""), boot), (read(1, "EXPECT_BFT_STEP", step), ""),
                     (read(2, "EXPECT_BFT_STEP", step), "")]
        best = {1: A, 2: B}
        check_roster(ledger, raw, snapshot, witnesses, best)
        with self.assertRaisesRegex(ValueError, "probe around the new bond"):
            check_roster(ledger, raw.removesuffix(live), snapshot, witnesses, best)
        with self.assertRaisesRegex(ValueError, "independent harness"):
            check_roster(ledger, raw, snapshot,
                         [*witnesses[:2], (read(2, "EXPECT_BFT_STEP", step.replace(FOURTH, LATE)), "")], best)

    def test_staking_requires_actual_reads_at_the_right_branch(self):
        before = SimpleNamespace(
            bonds={BOND: SimpleNamespace(target=FIRST, value=5, status="A")}, banks={FIRST: 10},
        )
        after = SimpleNamespace(bonds={}, banks={})
        ledger = SimpleNamespace(
            commits={A: {}, B: {}},
            blocks={
                A: SimpleNamespace(height=1, paid=before), B: SimpleNamespace(height=2, paid=after),
                **{str(index): None for index in range(6)},
            },
        )
        roster = f"BftRoster 4\nBlock {A} 1 {FIRST}:5 {FIRST}:10\nBlock {B} 2 - -\n"
        replay = "staking replay matches the node: 1 bonds, 1 banks and 1 hot keys over 2 blocks, pools checked"
        bank = f"finalizer {FIRST} bank: expected 10, actually 10; identity {FIRST}"
        absent = f"bond {BOND}: expected status 255 amount *, actually no such bond; identity {BOND}"
        witnesses = [
            (read(0, "EXPECT_FINALIZER_BANK", bank), ""), (read(1, "EXPECT_STAKING_REPLAY_MATCHES", replay), ""),
            (read(2, "EXPECT_BOND", absent), ""), (read(3, "EXPECT_STAKING_REPLAY_MATCHES", replay), ""),
        ]
        selected = {0: A, 1: A, 2: B, 3: B}
        check_staking(ledger, roster, witnesses, selected)
        with self.assertRaisesRegex(ValueError, "actual finalizer bank"):
            check_staking(ledger, roster, [(read(0, "EXPECT_FINALIZER_BANK", bank.replace(FIRST, SECOND)), ""),
                                           *witnesses[1:]], selected)
        with self.assertRaisesRegex(ValueError, "removal by reorganization"):
            check_staking(ledger, roster, witnesses, selected | {2: A})

    def test_open_failure_and_run_id_must_both_match(self):
        name = "crosslink_staking_actions_follow_their_branch"
        run = "s2-staking-trace-open-failure"
        rows = [dict(type="instr", run=run, test=name, index=0, kind="SET_PARAMS",
                     should_fail=False, accepted=True, failed=False, message="parameters set"),
                dict(type="test", run=run, test=name, instr_count=1, failed_count=0, passed=True)]
        label = " P SET_PARAMS (3 Supplied, roster 100)\n"
        warning = 'message="cannot open trace" key=STAKING_TRACE error="No such file"\n'
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            (path / "timings.jsonl").write_text("\n".join(json.dumps(row) for row in rows) + "\n")
            capture("staking", "open-failure", path, label + warning)
            with self.assertRaisesRegex(ValueError, "recorder open failure"):
                capture("staking", "open-failure", path, label)
            with self.assertRaisesRegex(ValueError, "recorder modes"):
                capture("staking", "off", path, label)

    def test_withdrawal_rejects_omitted_or_wrong_parent_read_and_wrong_verdict(self):
        parents = (A, B, R)
        submitted = (FIRST, SECOND, THIRD)
        candidates = ([], [1], [2])
        paths = ([G, A], [G, A, B], [G, A, B, R])
        before = SimpleNamespace(bonds={BOND: SimpleNamespace(status="U1")})
        spent = SimpleNamespace(bonds={})
        blocks = {parent: SimpleNamespace(paid=before, actions=[]) for parent in parents}
        outcomes, reads, verdicts = [], [], {}
        for i, (parent, block, path, candidate) in enumerate(zip(parents, submitted, paths, candidates, strict=True)):
            action = SimpleNamespace(block=block, parent=parent, key=BOND, tx=T, spends=FOURTH, kind="Withdraw")
            blocks[block] = SimpleNamespace(paid=spent if i == 2 else None, actions=[action])
            cited = path[candidate[0]] if candidate else "-"
            outcomes.append(dict(unbonded=1, parent=path, read=True, candidate=candidate, cited=cited, accepted=i == 2))
            reads.append(dict(block=parent, owner=parent, pointer=cited, bound=cited,
                              raw=cited, result=cited, chain=path))
            shown = "Some(1)" if i == 1 else "None"
            verdicts[block] = dict(
                accepted=i == 2,
                message=f"withdrawal waits for finality: unbonded at height 1, "
                        f"the chain has finalized {shown}, and must finalize 2 (PastUnbonding)",
            )
        ledger = SimpleNamespace(blocks=blocks, withdrawals=lambda: outcomes)
        self.assertEqual(check_withdrawal_deadline(ledger, reads, verdicts), outcomes)
        with self.assertRaisesRegex(ValueError, "three attempts"):
            check_withdrawal_deadline(ledger, reads[1:], verdicts)
        with self.assertRaisesRegex(ValueError, "parent lookup"):
            check_withdrawal_deadline(ledger, [dict(reads[0], owner=B), *reads[1:]], verdicts)
        with self.assertRaisesRegex(ValueError, "actual block verdict"):
            check_withdrawal_deadline(ledger, reads, verdicts | {FIRST: dict(verdicts[FIRST], accepted=True)})
        with self.assertRaisesRegex(ValueError, "withdrawal refusal"):
            check_withdrawal_deadline(ledger, reads, verdicts | {FIRST: dict(verdicts[FIRST], message="no funds")})
        outcomes[0]["read"] = False
        with self.assertRaisesRegex(ValueError, "parent lookup"):
            check_withdrawal_deadline(ledger, reads, verdicts)

    def test_hot_key_change_requires_two_measured_rosters_and_exact_versions(self):
        active = [(FIRST, 9), (SECOND, 8)]
        identities = ",".join(f"{key}:{weight}" for key, weight in active)
        steps = [
            read(40 + i * 2, "EXPECT_BFT_STEP",
                 f"BFT step: expected {height}.0 step 255, the engine is at {height}.0 Prevote; "
                 f"installed roster {identities}; key versions {i},0")
            for i, height in enumerate((30, 31))
        ]
        accepted = [(n, T, A) for n in range(1, 30)] + [(41, T, B), (43, BOND, R)]
        rosters = [dict(active=active, installed=[active]) for _ in range(31)]
        self.assertEqual(check_installed(steps, accepted, [], rosters, FIRST),
                         ((active, [0, 0]), (active, [1, 0])))
        with self.assertRaisesRegex(ValueError, "either engine view"):
            check_installed(steps[:1], accepted, [], rosters, FIRST)
        with self.assertRaisesRegex(ValueError, "live roster"):
            check_installed(steps, accepted, [], rosters[:-1] + [dict(active=active, installed=[])], FIRST)
        with self.assertRaisesRegex(ValueError, "key version"):
            check_installed(steps[:1] + [dict(steps[1], message=steps[1]["message"].replace("versions 1,0", "versions 0,0"))],
                            accepted, [], rosters, FIRST)
        with self.assertRaisesRegex(ValueError, "fixture target"):
            check_installed(steps, accepted, [], rosters, SECOND)
        with self.assertRaisesRegex(ValueError, "bracket"):
            check_installed(steps[:1] + [dict(steps[1], index=41)], accepted, [], rosters, FIRST)

    def test_hot_key_live_samples_bracket_the_rotation_decision(self):
        old, new = f"Live 30 0 {FIRST}:9\n", f"Live 31 0 {FIRST}:9\n"
        before = "Decision 29\n" + old * 2
        after = "Decision 30\n" + old + new * 2 + "Decision 31\n" + new
        measured = (([(FIRST, 9)], [0]), ([(FIRST, 9)], [1]))
        self.assertEqual(check_live_boundary(before + after, measured), [[1, 2], [5, 6]])
        with self.assertRaisesRegex(ValueError, r"Live 30\.0 roster"):
            check_live_boundary("Decision 29\n" + after, measured)
        with self.assertRaisesRegex(ValueError, r"Live 31\.0 roster"):
            check_live_boundary(before + after.replace("Live 31 0", "Live 31 1", 1), measured)
        with self.assertRaisesRegex(ValueError, r"Live 31\.0 roster"):
            check_live_boundary(before + "Decision 30\nDecision 31\n" + new, measured)
