"""Match installed roster identities before and after the key rotation snapshot."""

import argparse
import json
from pathlib import Path
import re
import sys

from harness_observations import ordered_observations
from participation import HASH, history
from replay import snapshot_rows
from snapshot_contract import check_readers, harness_output

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "consensus"))
from s2_roster.traces.roster import members, roster_rows


CASE = "crosslink_hot_key_takes_effect_at_the_next_roster_snapshot"
POW = re.compile(rf"LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)")
TFC = re.compile(rf"LOAD_POS \(({HASH}), snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)"
                 r"(?: \[ SHOULD_FAIL \])?")


def certificate_inputs(log, timing, rows, mode):
    observations, restarts = ordered_observations(timing, log, CASE + ("_control" if mode == "control" else ""))
    _, instructions = harness_output(log)
    labels = [step[2] for step in instructions]
    if (restarts or len(labels) != len(observations)
            or json.loads(timing.splitlines()[0])["run"] != f"s2-hot-key-{mode}"
            or any(label.split(" ", 1)[0] != row["kind"] for row, label in zip(observations, labels))):
        raise ValueError("inconsistent key rotation harness inputs")
    params = re.fullmatch(
        r"SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
        r"finality_offset: \d+ \}, roster \d+\)", labels[0]
    )
    if params is None:
        raise ValueError("missing chain-derived test parameters")

    heights, parents, accepted, rejected = {}, {}, [], []
    for row, label in zip(observations, labels, strict=True):
        if block := POW.fullmatch(label):
            h, child, parent = block.groups()
            if int(h) in heights or child in parents or row["accepted"] is not True:
                raise ValueError("duplicate or failed PoW admission")
            heights[int(h)], parents[child] = child, parent
        elif row["kind"] == "LOAD_POS":
            tfc = TFC.fullmatch(label)
            if tfc is None or tfc[2] not in parents:
                raise ValueError("missing TFC body or its first header's PoW ancestry")
            item = (row["index"], tfc[1], parents[tfc[2]])
            if row["accepted"] is True and not row["should_fail"]:
                accepted.append(item)
            elif row["accepted"] is False and row["should_fail"]:
                height = 30 + len(rejected)
                if row["message"] != f"rejected: the fat pointer is not a valid certificate for BFT height {height}":
                    raise ValueError("key rotation refusal did not come from the certificate")
                rejected.append(item)
            else:
                raise ValueError("inconsistent TFC verdict")
    expected = [(rows[0]["tfc"], heights[sum(map(int, params.groups()))]),
                *[(tfc, parent) for _, tfc, parent in accepted]]
    if (len(accepted) != (31 if mode == "control" else 30)
            or len(rejected) != (0 if mode == "control" else 2)
            or any(row["run"] != 1 or row["event"] != "Applied" for row in rows)
            or [(row["tfc"], row["firstParent"]) for row in rows] != expected):
        raise ValueError("published TFC history differs from actual accepted certificates")
    if rejected and (rejected[0][1:] != accepted[29][1:] or not rejected[0][0] < accepted[29][0] < rejected[1][0]):
        raise ValueError("new and old certificates were not compared around the rotation")
    check_readers(rows)
    return observations, accepted, rejected, expected


def check_installed(observations, accepted, rejected, rosters, target):
    samples = []
    for row in observations:
        if row["kind"] != "EXPECT_BFT_STEP":
            continue
        step = re.fullmatch(
            r"BFT step: expected (30|31)\.0 step 255, the engine is at \1\.0 \w+; "
            r"installed roster (\S+); key versions ([0-9]+(?:,[0-9]+)*)", row["message"] or ""
        )
        if row["accepted"] is not True or step is None:
            raise ValueError("missing actual engine roster or key versions")
        samples.append((row["index"], int(step[1]), members(step[2], ordered=True),
                        list(map(int, step[3].split(",")))))
    if len(samples) != 2:
        raise ValueError("missing either engine view at the rotation boundary")
    old, new = samples
    first_input = rejected[0][0] if rejected else accepted[29][0]
    next_input = rejected[1][0] if rejected else accepted[30][0]
    if ((old[1], new[1]) != (30, 31)
            or not accepted[28][0] < old[0] < first_input <= accepted[29][0] < new[0] < next_input):
        raise ValueError("engine views do not bracket the deciding certificate")
    for _, height, actual, versions in samples:
        before = rosters[height - 1]
        if (actual != before["active"] or not before["installed"]
                or any(actual != sample for sample in before["installed"]) or len(versions) != len(actual)):
            raise ValueError("live roster probe differs from the measured engine")
    ids = [identity for identity, _ in new[2]]
    if (old[2] != new[2] or any(version != 0 for version in old[3]) or target not in ids
            or new[3] != [int(identity == target) for identity in ids]):
        raise ValueError("expected only the fixture target's installed key version to change")
    return old[2:], new[2:]


def check_live_boundary(raw, samples):
    """Match the two measured round-zero views within their decision intervals."""
    rows = [line.split() for line in raw.splitlines()]
    decisions = {row[1]: index for index, row in enumerate(rows) if row[0] == "Decision"}
    if not {"29", "30"} <= decisions.keys():
        raise ValueError("missing decision before or at the hot-key boundary")
    intervals = (
        ("30", decisions["29"], decisions["30"]),
        ("31", decisions["30"], decisions.get("31", len(rows))),
    )
    witnessed = []
    for (height, before, after), (actual, _) in zip(intervals, samples, strict=True):
        indices = [i for i in range(before + 1, after) if rows[i][:2] == ["Live", height]]
        if not indices or any(rows[i][2] != "0" or members(rows[i][3], ordered=True) != actual
                              for i in indices):
            raise ValueError(f"Live {height}.0 roster does not match the engine in its decision interval")
        witnessed.append(indices)
    return witnessed


def reject_live_boundary_faults(raw, samples, witnessed):
    lines = raw.splitlines(keepends=True)
    earlier, later = witnessed
    first_new = later[0]
    wrong_round = lines.copy()
    wrong_round[first_new] = wrong_round[first_new].replace("Live 31 0 ", "Live 31 1 ", 1)
    for changed, height in (
        ([line for i, line in enumerate(lines) if i not in earlier], "30"),
        (wrong_round, "31"),
    ):
        try:
            check_live_boundary("".join(changed), samples)
        except ValueError as error:
            if f"Live {height}.0 roster" not in str(error):
                raise
        else:
            raise ValueError("accepted missing pre-decision or wrong-round live roster evidence")
    print("Rejected missing pre-decision and wrong-round live roster evidence.")


def reject_installation_faults(observations, accepted, rejected, rosters, target):
    """Keep the real certificate verdicts fixed while corrupting roster evidence."""
    before = rosters[30]
    after = next(row for row in observations if row["kind"] == "EXPECT_BFT_STEP"
                 and "expected 31.0" in row["message"])
    prefix, versions = after["message"].split("key versions ", 1)
    stale = dict(after, message=prefix + "key versions " + ",".join("0" for _ in versions.split(",")))
    missing, reordered = rosters.copy(), rosters.copy()
    missing[30] = dict(before, installed=[])
    reordered[30] = dict(before, installed=[list(reversed(sample)) for sample in before["installed"]])
    for label, inputs, records, diagnostic in (
        ("missing installed roster", observations, missing, "live roster probe differs"),
        ("reordered installed roster", observations, reordered, "live roster probe differs"),
        ("stale installed key versions", [stale if row is after else row for row in observations],
         rosters, "expected only the fixture target"),
    ):
        try:
            check_installed(inputs, accepted, rejected, records, target)
        except ValueError as error:
            if diagnostic not in str(error):
                raise
        else:
            raise ValueError(f"accepted {label}")
    print("Rejected missing/reordered roster probes and stale installed key versions.")


def check(directory, log, mode):
    snapshot = (directory / "BFT_SNAPSHOT_TRACE").read_text()
    rows = snapshot_rows(snapshot)
    observed, accepted, rejected, expected = certificate_inputs(
        log, (directory / "timings.jsonl").read_text(), rows, mode)
    writer = history((directory / "BFT_FINALITY_TRACE").read_text())
    if [event["snapshot"] for event in writer if event["decided"]] != [parent for _, parent in expected]:
        raise ValueError("writer and snapshot trace disagree on the installed history")
    raw_roster = (directory / "BFT_ROSTER_TRACE").read_text()
    roster = roster_rows(raw_roster, snapshot)
    targets = re.findall(rf"^BFT_HOT_KEY_HARNESS_TARGET ({HASH})$", log, re.M)
    if len(targets) != 1:
        raise ValueError("missing or ambiguous fixture rotation target")
    samples = check_installed(observed, accepted, rejected, roster, targets[0])
    live = check_live_boundary(raw_roster, samples)
    reject_live_boundary_faults(raw_roster, samples, live)
    if mode == "rejected":
        reject_installation_faults(observed, accepted, rejected, roster, targets[0])
    print(f"{mode}: matched both installed rosters to the engine and the certificate verdicts.")
    return expected, rejected, samples


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rejected", type=Path)
    parser.add_argument("rejected_log", type=Path)
    parser.add_argument("control", type=Path)
    parser.add_argument("control_log", type=Path)
    args = parser.parse_args()
    before, rejected, versions = check(args.rejected, args.rejected_log.read_text(), "rejected")
    after, _, other = check(args.control, args.control_log.read_text(), "control")
    if before != after[:-1] or rejected[-1][1:] != after[-1] or versions != other:
        raise ValueError("the control changed the TFC history or measured engine configuration")
