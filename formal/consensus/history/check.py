"""Compare a fixed target with the same database after each real restart."""

import argparse
from itertools import groupby
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec/DecisionHistory.tla"
sys.path[:0] = [str(HERE.parent), str(HERE.parents[1] / "fork_choice/traces")]
from checks import ROOT, cargo, expect, scene, tla, tlc
from participation import history
from replay import snapshot_rows
from s2_roster.traces.roster import check_rows, roster_rows

DELAY = "bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back"
STOP = "dropping_bft_at_the_reorg_depth_records_it_and_keeps_pow_running"
SCENES = ("bft_decision_whose_row_fails_to_write_is_not_applied", DELAY, DELAY + "_control", STOP)
CHANNELS = ("BFT_SNAPSHOT_TRACE", "BFT_ROSTER_TRACE", "BFT_FINALITY_TRACE")
CASES = ("every_prefix_rebuilds_the_same_voting_context",
         "a_mismatched_stored_certificate_cannot_restart_voting",
         "a_bad_certificate_cannot_mark_an_absent_snapshot_as_decided",
         "snapshot_arrival_does_not_release_a_bad_stored_certificate",
         "external_rejection_keeps_the_verified_prefix")


def storage():
    prefix = "new_network::bft::tests::replay::"
    result = subprocess.run(cargo("test", "-p", "zebra-state", "--lib", "--",
                                  "--exact", *(prefix + name for name in CASES)),
                            cwd=ROOT / "zebra-crosslink", text=True, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, timeout=1800)
    if result.returncode or any(f"{prefix}{name} ... ok" not in result.stdout for name in CASES):
        raise SystemExit(result.stdout)
    print(f"{len(CASES)} replay, repair and external rejection tests passed.")


def recoveries(name, data):
    snapshots = snapshot_rows(data["BFT_SNAPSHOT_TRACE"])
    voters = roster_rows(data["BFT_ROSTER_TRACE"], data["BFT_SNAPSHOT_TRACE"])
    events = history(data["BFT_FINALITY_TRACE"])
    processes = 3 if name == STOP else 2
    if len(snapshots) != processes * 4 or sum(e["boot"] for e in events) != processes:
        raise ValueError("missing restart or decision")
    # Check the actual host inputs, voter order and any installed engine
    # rosters separately. Equality of two wrong answers is insufficient.
    # Only the last, discarded snapshot on each B4 restart lacks its
    # aggregate. Its exact identity is still checked below.
    missing = [(v["run"], v["height"]) for v in voters if v["source"] is None]
    if missing != ([(2, 3), (3, 3)] if name == STOP else []):
        raise ValueError("unexpected missing aggregate")
    expect(check_rows(voters), f"{name} roster", states=len(voters) - len(missing))
    runs = []
    for run, group in groupby(zip(snapshots, voters, strict=True), key=lambda p: p[0]["run"]):
        expected = "Applied" if run == 1 else "Dropped" if name == STOP else "Restored"
        entries = []
        for s, v in group:
            if (s["event"] != expected or s["tfc"] != s["publishedTFC"]
                    or s["firstParent"] != s["publishedSnapshot"]
                    or s["firstParent"] != s["chainSnapshot"]):
                raise ValueError("publication disagrees with the decided TFC")
            # Power equality is exact, including values beyond TLC's integer range.
            def members(field):
                return [(key, str(power)) for key, power in v[field]]
            entries.append(dict(tfc=s["tfc"], snapshot=s["firstParent"],
                                roster=dict(selected=members("selected"), active=members("active"))))
        if run != len(runs) + 1 or len(entries) != 4:
            raise ValueError("expected genesis and exactly three decisions in each run")
        runs.append(entries)
    live = runs[0]
    if [e["snapshot"] for e in events if e["decided"]] != [d["snapshot"] for d in live]:
        raise ValueError("wrong live decision sequence")
    if sum(e["event"] == "Replay" for e in events) != int(name == DELAY):
        raise ValueError("missing or unexpected delayed replay")
    samples = []
    run = 0
    for event in events:
        if event["boot"]:
            run += 1
            count = len(live) - int(name == DELAY)
        if run == 1:
            continue
        if event["event"] == "Replay":
            # The finality channel renders TFCs using Zebra's reversed block
            # hash display. The snapshot channel uses the TFC's raw byte order.
            if (event["outputs"] or count >= len(live)
                    or bytes.fromhex(event["args"][0])[::-1].hex() != runs[run - 1][count]["tfc"]):
                raise ValueError("output before repair or wrong delayed TFC")
            count += 1
        restored = runs[run - 1][:count]
        if event["snapshot"] != restored[-1]["snapshot"] or event["stopped"] != (name == STOP):
            raise ValueError("wrong restored tip or B4 status")
        observation = dict(live=live, restored=restored, stopped=event["stopped"],
                           suspended=event["suspended"], task=event["task"],
                           output=any(o != "Stop" for o in event["outputs"]))
        if event["boot"] or observation != samples[-1]:
            samples.append(observation)
    if count != len(live) or samples[-1]["suspended"]:
        raise ValueError("scenario did not finish replay")
    return samples


def check(samples, name, fault=False):
    result = tlc(HERE / "HistoryReplay.tla", HERE / "HistoryReplay.cfg", SPEC,
                 records=[tla(s) for s in samples])
    expect(result, name, states=len(samples), violation="ObservedRecovery" if fault else None)


def nodes(capture=scene):
    for name in SCENES:
        samples = recoveries(name, capture(name, *CHANNELS))
        check(samples, name)
        if name == STOP:
            check([dict(samples[-1], output=True)], "output after permanent stop", True)
        if name != DELAY:
            continue
        check([dict(samples[0], task=True)], "early engine startup", True)
        check([dict(samples[0], suspended=False)], "lost hold", True)
        ready = samples[-1]
        for field, wrong in (("tfc", "other"), ("snapshot", "other"),
                             ("roster", dict(selected=[], active=[]))):
            changed = list(ready["restored"])
            changed[1] = dict(changed[1], **{field: wrong})
            check([dict(ready, restored=changed)], f"wrong intermediate {field}", True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--model-only", action="store_true")
    group.add_argument("--storage-only", action="store_true")
    group.add_argument("--node-only", action="store_true")
    group.add_argument("--native-only", action="store_true")
    group.add_argument("--native-recording-only", action="store_true")
    group.add_argument("--native-continuation-only", action="store_true")
    group.add_argument("--native-handover-only", action="store_true")
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    if options.native_handover_only:
        sys.path.insert(0, str(HERE.parent / "catchup"))
        from native_handover import WIRE_CASE, run
        run(options.output, WIRE_CASE)
        raise SystemExit(0)
    if options.native_continuation_only:
        sys.path.insert(0, str(HERE.parent / "catchup"))
        from native_continuation import recording_controls
        recording_controls(options.output)
        raise SystemExit(0)
    if options.native_only or options.native_recording_only:
        sys.path.insert(0, str(HERE.parent / "catchup"))
        from native_composition import run, recording_controls
        if options.native_recording_only:
            recording_controls(options.output)
        else:
            run(options.output)
        raise SystemExit(0)
    if not (options.storage_only or options.node_only):
        expect(tlc(HERE / "History.tla", HERE / "History.cfg", SPEC), "recovery", states=21)
        from handover import model
        model()
    if not (options.model_only or options.node_only):
        storage()
    if not (options.model_only or options.storage_only):
        nodes()
    if not (options.model_only or options.storage_only or options.node_only):
        sys.path.insert(0, str(HERE.parent / "catchup"))
        from native_composition import run, recording_controls
        run()
        recording_controls()
        from native_continuation import recording_controls as continuation_recordings
        continuation_recordings(options.output)
        from native_handover import WIRE_CASE, run as handover
        handover(case=WIRE_CASE)
