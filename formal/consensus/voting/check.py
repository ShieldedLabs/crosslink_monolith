"""Replay Tenderlink's admitted ordinary frames against the strict voting rules."""

import argparse
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import engine_capture, expect, scene, tla, tlc
from power import limbs, reduced

ENGINE = (
    "packaged_jump_weighted_max_and_self_exclusion",
    "heavy_future_and_same_frame_rows",
    "separate_frames_do_not_accumulate_future",
    "complete_group_repairs_conflict_but_never_own_row",
    "jump_deterministic_phase_then_nil_first_ties",
    "same_frame_jump_preserves_sparse_positions_and_sequential_conflict_choices",
    "rx_quorum_deduplicates_across_groups_and_excludes_whole_malformed_group",
    "form_b_waits_then_late_polka_updates_valid_without_second_precommit",
)
NODE = (
    "bft_votes_under_the_wrong_namespace_do_not_count",
    "bft_node_locked_on_a_value_does_not_prevote_a_fresh_one",
    "bft_node_locked_on_a_value_precommits_a_later_quorum",
    "bft_round_decides_the_nodes_proposal",
)


def number(s):
    if not s.isascii() or not s.isdecimal() or str(int(s)) != s or int(s) >= 2**64:
        raise ValueError(f"invalid integer {s}")
    return int(s)


def flag(s):
    if s not in ("false", "true"):
        raise ValueError("bad flag")
    return s == "true"


def parse(line):
    (event, height, old, started, me, powers, signed, prior, admitted, positions, new,
     target, proof, table, pv, pv_ok, pc, pc_ok) = line.split()
    weights = list(map(number, powers.split(",")))
    n = len(weights)
    if event != "Receive" or not all(weights) or 3 * sum(weights) >= 2**64:
        raise ValueError("unexpected event or invalid roster")
    if n > 32768:
        raise ValueError("roster too large for base-65536 column sums")

    def votes(field):
        out = []
        for item in [] if field == "-" else field.split(","):
            h, r, phase, signer, value = item.split(":")
            if h != height or phase not in ("V", "C", "E") or number(signer) >= n:
                raise ValueError("vote outside the frame's height, phases or roster")
            out.append(dict(round=number(r), phase=phase, signer=number(signer)+1, value=number(value)))
        return out

    def count(total, ok):
        return dict(power=limbs(number(total)), quorum=flag(ok))

    frame, own, before = votes(admitted), votes(signed), votes(prior)
    local = 0 if me == "-" else number(me)+1
    if (local > n or not len(frame) <= number(positions) <= n+1
            or any(v["signer"] != local or v not in before for v in own)
            or any(v["round"] != number(old) or v["phase"] == "E" for v in before)):
        raise ValueError("inconsistent frame or previous vote table")
    return dict(height=number(height), old=number(old), started=flag(started), me=local,
                weights=reduced(tuple(weights)), raw=list(map(limbs, weights)),
                own=own, before=before, frame=frame,
                new=number(new), target=0 if target == "-" else number(target), proof=votes(proof),
                after=votes(table), counts=dict(V=count(pv, pv_ok), C=count(pc, pc_ok)))


def rows(text):
    if not text.startswith("Tally 1\n") or not text.endswith("\n") or text.count("\n") < 2:
        raise ValueError("incomplete tally capture")
    return [parse(line) for line in text.splitlines()[1:]]


CONFIGS = {"TL11": "JumpReplay.cfg", "Votes": "TallyReplay.cfg"}


def check(data, rule):
    return tlc(HERE / "TallyReplay.tla", HERE / CONFIGS[rule], HERE.parent / "spec/Voting.tla",
               records=list(map(tla, data)))


def replay(data, label, rules=CONFIGS):
    for rule in rules:
        expect(check(data, rule), f"{label} {rule}", states=len(data))


def faults(data, rule):
    def reject(label, invariant, **row):
        expect(check([row], rule), label, violation=invariant)

    jump = next(r for r in data if r["new"] == 3 and r["old"] == 0)
    if rule == "TL11":
        reject("Skip supported jump", "ObservedJump", **dict(jump, new=0, target=0, proof=[]))
        reject("Jump too far", "ObservedJump", **dict(jump, new=5, target=5))
        reject("Repeated witness", "ObservedJump", **dict(jump, proof=jump["proof"]*2))
        return
    reject("Merge before jump", "ObservedRows", **dict(jump, after=[]))
    own = next(r for r in data if r["own"] and any(
        v["signer"] == r["me"] and v not in r["own"] for v in r["frame"]))
    reject("Replace own vote", "ObservedRows", **dict(own, after=own["frame"]))
    # Repeating an identical row preserves signer sets and power totals. The
    # active table must reject it even if the frame would overwrite that row.
    for field in ("before", "own", "after"):
        table = own[field]
        reject(f"Duplicate {field} row", "ObservedBound", **{**own, field: table + [table[0]]})
    reject("Wrong quorum", "ObservedPower", **dict(jump, counts=dict(
        jump["counts"], V=dict(jump["counts"]["V"], quorum=not jump["counts"]["V"]["quorum"]))))


def table_boundaries():
    """Change one row without changing either phase total."""
    def vote(i, value):
        return dict(signer=i, round=0, phase="V", value=value)

    prior = vote(1, 1)
    frame = [vote(i, 2) for i in (1, 2, 3)]
    for local, n in ((False, 2), (True, 3)):
        table = [prior, *frame[1:n]]
        row = dict(started=True, me=1 if local else 0, old=0, new=0, target=0, proof=[],
                   frame=frame[:n], own=[prior] if local else [], before=[prior], after=table,
                   weights=[1]*3, raw=[limbs(1)]*3,
                   counts=dict(V=dict(power=limbs(n), quorum=n == 3),
                               C=dict(power=limbs(0), quorum=False)))
        label = "Own vote against a quorum" if local else "Replacement at exactly two thirds"
        expect(check([row], "Votes"), label, states=1)
        expect(check([dict(row, after=frame[:n])], "Votes"), label + " changed",
               violation="ObservedRows")
        if not local:
            wrong = [dict(prior, round=1), *table[1:]]
            expect(check([dict(row, after=wrong)], "Votes"), "Wrong round", violation="ObservedRows")


def power_boundaries():
    """Exercise carries, an exact tie and a one-unit margin in the original units."""
    unit = 2_000_000_000_000_000_000
    raw = (unit-1, unit, unit+1)
    counts = dict(V=dict(power=limbs(2*unit), quorum=False),
                  C=dict(power=limbs(2*unit+1), quorum=True))
    table = [dict(signer=n, round=0, phase=phase, value=1)
             for phase, seats in (("V", (1,3)), ("C", (2,3))) for n in seats]
    row = dict(started=True, me=0, old=0, new=0, target=0, proof=[], frame=[], own=[],
               before=table, after=table, counts=counts, raw=list(map(limbs,raw)), weights=reduced(raw))
    expect(check([row], "Votes"), "Exact 64-bit sums at the two-thirds boundary", states=1)
    wrong = dict(counts, V=dict(power=limbs(2*unit-1), quorum=False))
    expect(check([dict(row, counts=wrong)], "Votes"), "One missing unit", violation="ObservedPower")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--node", action="store_true", help="include live Zebra scenes")
    mode.add_argument("--model-only", action="store_true")
    mode.add_argument("--engine-only", action="store_true")
    mode.add_argument("--node-only", action="store_true")
    mode.add_argument("--replay", type=Path, nargs="+", metavar="TALLY_TRACE")
    parser.add_argument("--rule", choices=CONFIGS, help="check only this part of the frame")
    args = parser.parse_args()
    rules = [args.rule] if args.rule else list(CONFIGS)
    if args.replay:
        for path in args.replay:
            data = rows(path.read_text())
            replay(data, path.name, rules)
        return
    if not args.node_only and not args.engine_only:
        if "TL11" in rules:
            expect(tlc(HERE / "JumpCases.tla", HERE / "JumpCases.cfg", HERE.parent / "spec/Voting.tla"),
                       "Strict thresholds and weighted jumps", states=2048)
        if "Votes" in rules:
            expect(tlc(HERE / "TableCases.tla", HERE / "TableCases.cfg", HERE.parent / "spec/Voting.tla"),
                       "Equivocation, local votes and active table bounds", states=1728)
            table_boundaries()
            power_boundaries()
    if not args.node_only and not args.model_only:
        data = rows(engine_capture(ENGINE, "TALLY_TRACE")["TALLY_TRACE"])
        replay(data, "Tenderlink", rules)
        for rule in rules:
            faults(data, rule)
    if args.node or args.node_only:
        for case in NODE:
            data = rows(scene(case, "TALLY_TRACE")["TALLY_TRACE"])
            replay(data, case, rules)


if __name__ == "__main__":
    main()
