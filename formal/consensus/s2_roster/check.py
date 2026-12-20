"""Check S2 roster sources, slash-fork windows and faulty policies."""

import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[3]
MODEL = Path(__file__).resolve().parent / "models"
SPEC = ROOT / "formal/consensus/spec/Roster.tla"
CASES = ("Baseline", "Best", "Fin", "NoCarry", "MissingFallback", "ZeroOnly", "Mixed")


sys.path.insert(0, str(ROOT / "formal/fork_choice/traces"))
from participation import history
from traces.roster import check_rows, roster_rows


def node_scene(name):
    with tempfile.TemporaryDirectory() as tmp:
        roster, snapshots, finality = (Path(tmp) / key for key in ("roster", "snapshots", "finality"))
        env = dict(os.environ, BFT_ROSTER_TRACE=str(roster), BFT_SNAPSHOT_TRACE=str(snapshots),
                   BFT_FINALITY_TRACE=str(finality), CROSSLINK_TEST_TIMINGS="off")
        result = subprocess.run(
            ["cargo", "test", "--locked", "-p", "zebrad", "--test", "crosslink",
             f"crosslink_roster_source_{name}_fin", "--", "--exact", "--nocapture"],
            cwd=ROOT / "zebra-crosslink", env=env, text=True, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, timeout=1800,
        )
        if result.returncode:
            raise SystemExit(result.stdout)
        rows = roster_rows(roster.read_text(), snapshots.read_text())
        decisions = [r for r in history(finality.read_text()) if r["decided"]]
    if len(rows) != 4 or [r["snapshot"] for r in rows] != [r["snapshot"] for r in decisions]:
        raise ValueError(f"{name}: incomplete or inconsistent TFC history")
    last = decisions[-1]
    if (last["fin"] not in last["best"] or last["snapshot"] in last["best"]
            or not last["held"] or last["stopped"] or not last["aggregate"]):
        raise ValueError(f"{name}: expected a live decision on a competing branch")
    result = check_rows(rows)
    if result.returncode or "Model checking completed. No error has been found." not in result.stdout:
        raise SystemExit(result.stdout)
    return rows, last["best"], last["fin"]


def check_pair():
    early, best, fin = node_scene("early")
    late, other_best, other_fin = node_scene("late")
    if best != other_best or fin == other_fin:
        raise ValueError("expected identical best chains with distinct local finality")
    if early != late:
        raise ValueError("the paired nodes disagree on TFC history, stake inputs or roster")
    print("Paired nodes agree on all four decisions with different local fin.")

    # Substitute fin's balances for both the lookup and its output, leaving the TFC intact.
    wrong = next(row["expected"] for row in early if row["snapshot"] == fin)
    if not wrong or wrong == early[-1]["expected"] or any(power == 0 for _, power in wrong):
        raise ValueError("expected a distinct, positive-stake aggregate at fin")
    last = early[-1]
    if (any(r["eligible"] != r["selected"] for r in early[:-1])
            or len(last["selected"]) != 2 or len(last["eligible"]) != 1
            or len(last["rules"]) != 1 or last["rules"][0][0] != 4
            or last["rules"][0][2] != wrong[0][0]):
        raise ValueError("expected the incumbent to be excluded for the first time at height 4")
    for fault, mutated in [
        ("using fin's balances", dict(last, source=wrong, selected=wrong, eligible=[])),
        ("delaying a slash fork", dict(last, eligible=last["selected"])),
    ]:
        result = check_rows([*early[:-1], mutated])
        if result.returncode != 12 or "Invariant ObservedS2Roster is violated" not in result.stdout:
            raise SystemExit(f"failed to detect {fault}\n{result.stdout}")
        print(f"Detected {fault} in the node trace.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--node", action="store_true", help="also run and replay two Zebra nodes")
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp)
        for path in (SPEC, MODEL / "RosterSource.tla", MODEL / "Exclusions.tla"):
            shutil.copy(path, target)
        expected_states = {"Baseline": 48, "Exclusions": 24}
        for case in (*CASES, "Exclusions"):
            module = "Exclusions" if case == "Exclusions" else "RosterSource"
            config = MODEL / ("Exclusions.cfg" if case == "Exclusions" else f"S2Roster{case}.cfg")
            shutil.copy(config, target)
            result = subprocess.run(
                [shutil.which("tlc") or "tlc", "-workers", "1",
                 "-metadir", str(target / (case + ".states")),
                 "-config", config.name, f"{module}.tla"],
                cwd=target, text=True, stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT, timeout=120,
            )
            if case in expected_states:
                counts = re.search(r"(\d+) states generated, (\d+) distinct states found", result.stdout)
                good = (result.returncode == 0
                        and "Model checking completed. No error has been found." in result.stdout
                        and counts and int(counts[2]) == expected_states[case])
            else:
                good = result.returncode == 12 and "Invariant S2Roster is violated" in result.stdout
            if not good:
                print(result.stdout)
                raise SystemExit(f"S2 roster model {case} failed its expected outcome")
            label = f"{expected_states[case]} states" if case in expected_states else "fault detected"
            print(f"{case}: {label}")

    if args.node:
        check_pair()


if __name__ == "__main__":
    main()
