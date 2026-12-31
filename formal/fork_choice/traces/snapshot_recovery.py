"""Audit the late publication of a stored TFC after its PoW snapshot returns."""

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
from s2_roster.traces.roster import roster_rows


CASE = "crosslink_bft_restart_losing_a_decided_snapshot_takes_the_stored_decision_in_once_it_is_back"
POW = re.compile(rf"LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)")
TFC = re.compile(rf"LOAD_POS \(({HASH}), snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)")


def recovery_inputs(timing, log, mode, genesis_tfc):
    name = CASE if mode == "missing" else CASE + "_control"
    typed, restarts = ordered_observations(timing, log, name)
    _, instructions = harness_output(log)
    labels = [instruction[2] for instruction in instructions]
    if (len(restarts) != 1 or restarts[0][1] != "aborting"
            or json.loads(timing.splitlines()[0])["run"] != f"b1-late-{mode}"
            or len(labels) != len(typed) + 1
            or any(labels[row["index"]].split(" ", 1)[0] != row["kind"] for row in typed)):
        raise ValueError("harness restart or observations differ from the recovery scene")
    restart = restarts[0][0]
    prefix = labels[:restart]
    config = re.fullmatch(
        r"SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
        r"finality_offset: \d+ \}, roster \d+\)", prefix[0] if prefix else "")
    if config is None:
        raise ValueError("missing chain-derived BFT bootstrap configuration")
    h1 = sum(map(int, config.groups()))

    admissions, decisions = {}, []
    for label in prefix:
        if block := POW.fullmatch(label):
            height, hash_, parent = block.groups()
            height = int(height)
            if height != len(admissions) + 1 or (height > 1 and parent != admissions[height - 1][0]):
                raise ValueError("old PoW admissions are missing, reordered or off the original branch")
            admissions[height] = (hash_, parent)
        elif decision := TFC.fullmatch(label):
            by_hash = {hash_: parent for hash_, parent in admissions.values()}
            if decision[2] not in by_hash:
                raise ValueError("submitted TFC first header was not previously admitted")
            decisions.append((decision[1], by_hash[decision[2]]))
    if h1 not in admissions or len(decisions) != 3:
        raise ValueError("missing genesis ancestor or signed imports")
    expected = [(genesis_tfc, admissions[h1][0]), *decisions]
    if len({tfc for tfc, _ in expected}) != 4 or len({parent for _, parent in expected}) != 4:
        raise ValueError("duplicate TFC or snapshot in the recovery fixture")

    restored = 3 if mode == "missing" else 4
    lengths = [(row["index"], row["message"]) for row in typed if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    restores = [(row["index"], row["message"]) for row in typed if row["kind"] == "EXPECT_BFT_RESTORES"]
    if ([message for _, message in lengths] != [
            f"PoS chain length: expected {count}, actually {count}" for count in (4, restored, 4)]
            or [message for _, message in restores] != [
                f"BFT restores: expected 1, held any; the node has restored 1 time(s), held {held}"
                for held in ("true" if mode == "missing" else "false", "false")]):
        raise ValueError("harness reads lack the restored prefix or completed recovery")

    resubmissions, recovered = [], []
    for row in typed:
        if row["index"] <= restart or row["kind"] != "LOAD_POW":
            continue
        load = POW.fullmatch(labels[row["index"]])
        if load is None or row["accepted"] is not True:
            raise ValueError("missing successful PoW recovery input")
        height, hash_, parent = load.groups()
        if admissions.get(int(height)) != (hash_, parent):
            raise ValueError("resubmitted block differs from the original PoW input")
        resubmissions.append((row["index"], int(height)))
        recovered.append(hash_)
    if not resubmissions:
        raise ValueError("no PoW blocks resubmitted after restart")
    cut = resubmissions[0][1]
    expected_restart = (f"RESTART (abort, losing non-finalized blocks from {cut})"
                        if mode == "missing" else "RESTART (abort)")
    if (labels[restart] != expected_restart or admissions[cut][0] != expected[-1][1]
            or [height for _, height in resubmissions] != list(range(cut, len(admissions) + 1))
            or not lengths[0][0] < restart < lengths[1][0] < restores[0][0] < resubmissions[0][0]
            <= resubmissions[-1][0] < lengths[2][0] < restores[1][0]):
        raise ValueError("the harness does not bracket the missing snapshot with PoW recovery")
    return expected, list(admissions.values()), recovered


def check_publications(rows, expected):
    publications = [(number, event, tfc, parent)
                    for number, event in ((1, "Applied"), (2, "Restored"))
                    for tfc, parent in expected]
    if [(row["run"], row["event"], row["tfc"], row["firstParent"]) for row in rows] != publications:
        raise ValueError("snapshot publications differ from the exact admitted TFC history")
    check_readers(rows)


def check_writer(events, expected, original, recovered, mode):
    boots = [i for i, row in enumerate(events) if row["boot"]]
    if len(boots) != 2:
        raise ValueError("missing or extra writer lifetime")
    _, reopen = boots
    first, boot, later = events[:reopen], events[reopen], events[reopen + 1:]
    if ([tuple(row["args"][:2]) for row in first if row["commit"]] != original
            or [row["snapshot"] for row in first if row["decided"]] != [parent for _, parent in expected]
            or any(row["decided"] for row in later)):
        raise ValueError("writer shows a missing or new admission or decision before recovery")
    tfc, parent = expected[-1]
    replays = [row for row in later if row["event"] == "Replay"]
    commits = [row["args"][0] for row in later if row["commit"]]
    if mode == "control":
        if boot["snapshot"] != parent or boot["suspended"] or boot["pending"] != "-" or replays or commits:
            raise ValueError("control did not hold its complete history at startup")
        return

    # Replay and pending print a TFC ID using the PoW hash display convention.
    writer_tfc = bytes.fromhex(tfc)[::-1].hex()
    if (boot["snapshot"] != expected[-2][1] or parent in boot["best"]
            or not boot["suspended"] or boot["pending"] != writer_tfc or commits != recovered
            or len(replays) != 1):
        raise ValueError("writer did not wait for the exact missing snapshot and TFC")
    replay, = replays
    admission, = [row for row in later if row["commit"] and row["args"][0] == parent]
    if (not admission["sequence"] < replay["sequence"] or replay["snapshot"] != parent
            or replay["args"] != [writer_tfc] or not replay["held"] or not replay["aggregate"]
            or replay["suspended"] or replay["pending"] != "-"):
        raise ValueError("stored TFC was not published once after its snapshot admission")


def check_roster(raw, snapshot):
    rows = roster_rows(raw, snapshot)
    fields = ("tfc", "snapshot", "source", "expected", "selected", "ranked", "active", "keys", "rules", "cap")
    for old, new in zip(rows[:4], rows[4:], strict=True):
        if new["source"] is None or any(old[key] != new[key] for key in fields):
            raise ValueError("restored roster differs from its earlier known snapshot")
    last = rows[-1]
    if (not last["active"] or not last["installed"]
            or any(installed != last["active"] for installed in last["installed"])):
        raise ValueError("the restored tip did not install its measured next roster")


def check(directory, log, mode):
    snapshot = (directory / "BFT_SNAPSHOT_TRACE").read_text()
    rows = snapshot_rows(snapshot)
    expected, original, recovered = recovery_inputs(
        (directory / "timings.jsonl").read_text(), log, mode, rows[0]["tfc"])
    check_publications(rows, expected)
    check_writer(history((directory / "BFT_FINALITY_TRACE").read_text()), expected, original, recovered, mode)
    check_roster((directory / "BFT_ROSTER_TRACE").read_text(), snapshot)
    print(f"{mode}: matched eight snapshot publications and the installed roster after restart.")
    return expected, original


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("missing", type=Path)
    parser.add_argument("missing_log", type=Path)
    parser.add_argument("control", type=Path)
    parser.add_argument("control_log", type=Path)
    args = parser.parse_args()
    if check(args.missing, args.missing_log.read_text(), "missing") != check(
            args.control, args.control_log.read_text(), "control"):
        raise ValueError("the two recovery runs admitted different PoW or TFC histories")
