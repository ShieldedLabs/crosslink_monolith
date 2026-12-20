"""Replay Tenderlink's admitted ordinary frames against the strict voting rules."""

import argparse
from math import gcd
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from checks import ROOT, expect, scene, tla, tlc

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
    # Scaling every power by the same positive divisor preserves both strict inequalities.
    unit = gcd(*weights)
    if 3 * sum(weights) // unit >= 2**31:
        raise ValueError("reduced roster too large for TLC integers")

    def votes(field):
        out = []
        for item in [] if field == "-" else field.split(","):
            h, r, phase, signer, value = item.split(":")
            if h != height or phase not in ("V", "C", "E") or number(signer) >= n:
                raise ValueError("vote outside the frame's height, phases or roster")
            out.append(dict(round=number(r), phase=phase, signer=number(signer)+1, value=number(value)))
        return out

    def count(total, ok):
        value, remainder = divmod(number(total), unit)
        if remainder:
            raise ValueError("tally is not a multiple of the common unit")
        return dict(power=value, quorum=flag(ok))

    frame, own, before = votes(admitted), votes(signed), votes(prior)
    local = 0 if me == "-" else number(me)+1
    if (local > n or not len(frame) <= number(positions) <= n+1
            or any(v["signer"] != local or v not in before for v in own)
            or any(v["round"] != number(old) or v["phase"] == "E" for v in before)):
        raise ValueError("inconsistent frame or previous vote table")
    return dict(height=number(height), old=number(old), started=flag(started), me=local,
                weights=[w//unit for w in weights], own=own, before=before, frame=frame,
                new=number(new), target=0 if target == "-" else number(target), proof=votes(proof),
                after=votes(table), counts=dict(V=count(pv, pv_ok), C=count(pc, pc_ok)))


def rows(text):
    if not text.startswith("Tally 1\n") or not text.endswith("\n") or text.count("\n") < 2:
        raise ValueError("incomplete tally capture")
    return [parse(line) for line in text.splitlines()[1:]]


def check(data):
    return tlc(HERE / "TallyReplay.tla", HERE / "TallyReplay.cfg", HERE.parent / "spec/Voting.tla",
               records=list(map(tla, data)))


def engine():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "frames"
        env = {k: v for k, v in os.environ.items() if not k.endswith("_TRACE")}
        env["TALLY_TRACE"] = str(path)
        result = subprocess.run(["cargo", "test", "--locked", "--lib", "--", "--test-threads=1",
                                 *ENGINE], cwd=ROOT / "tenderlink", env=env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=1200)
        if result.returncode or not all(f"::{case} ... ok" in result.stdout for case in ENGINE):
            raise SystemExit(result.stdout)
        return rows(path.read_text())


def faults(data):
    def reject(label, invariant, **row):
        expect(check([row]), label, violation=invariant)

    jump = next(r for r in data if r["new"] == 3 and r["old"] == 0)
    reject("Skip supported jump", "ObservedJump", **dict(jump, new=0, target=0, proof=[]))
    reject("Jump too far", "ObservedJump", **dict(jump, new=5, target=5))
    reject("Repeated witness", "ObservedJump", **dict(jump, proof=jump["proof"]*2))
    reject("Merge before jump", "ObservedRows", **dict(jump, after=[]))
    own = next(r for r in data if r["own"] and any(
        v["signer"] == r["me"] and v not in r["own"] for v in r["frame"]))
    reject("Replace own vote", "ObservedRows", **dict(own, after=own["frame"]))
    reject("Wrong quorum", "ObservedPower", **dict(jump, counts=dict(
        jump["counts"], V=dict(jump["counts"]["V"], quorum=not jump["counts"]["V"]["quorum"]))))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--node", action="store_true", help="include live Zebra scenes")
    mode.add_argument("--replay", type=Path, nargs="+", metavar="TALLY_TRACE")
    args = parser.parse_args()
    if args.replay:
        for path in args.replay:
            data = rows(path.read_text())
            expect(check(data), path.name, states=len(data))
        return
    expect(tlc(HERE / "JumpCases.tla", HERE / "JumpCases.cfg", HERE.parent / "spec/Voting.tla"),
           "Strict thresholds and weighted jumps", states=2048)
    data = engine()
    expect(check(data), "Tenderlink", states=len(data))
    faults(data)
    if args.node:
        for case in NODE:
            data = rows(scene(case, "TALLY_TRACE")["TALLY_TRACE"])
            expect(check(data), case, states=len(data))


if __name__ == "__main__":
    main()
