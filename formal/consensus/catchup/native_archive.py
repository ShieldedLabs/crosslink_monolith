"""Match native STP decision replies to fixture bytes across engine advance and reopen."""

import argparse
import json
from pathlib import Path
import re
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE.parents[1] / "fork_choice/traces"))
from checks import scene
from harness_observations import ordered_observations
from participation import history

CASE = "native_decision_service_crosses_retirement_and_reopen"
HASH = r"[0-9a-f]{64}"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def project(capture):
    log, timing = capture["log"], capture["timing"]
    manifest = re.findall(rf"^NativeRepair Decision (\d+) ({HASH}) ([0-9a-f]+)$", log, re.M)
    require(manifest and len(set(manifest)) == 1, "missing or changed decision fixture")
    height, block, expected = manifest[0]
    require(height == "1" and bytes.fromhex(expected)[0] == 0x42, "wrong decision response type or height")
    rows, restarts = ordered_observations(timing, log, "crosslink_" + CASE)
    require(len(restarts) == 1 and restarts[0][1] == "aborting", "missing abort/reopen boundary")
    calls = [row for row in rows if row["kind"] == "NATIVE_BFT_REQUEST"]
    require(len(calls) == 3, "missing or duplicate native response")
    sessions = []
    for row in calls:
        match = re.fullmatch(rf"NATIVE_BFT_REQUEST height (\d+), session ([0-9a-f]{{128}}), reply ([0-9a-f]+)",
                             row["message"] or "")
        require(row["accepted"] is True and not row["should_fail"] and match is not None,
                "native request lacks an accepted receive witness")
        require(match[1] == height and match[3] == expected, "received native decision differs from fixture bytes")
        sessions.append(match[2])
    require(sessions[0] == sessions[1] and sessions[1] != sessions[2],
            "native session was replaced during advance or reused across reopen")
    require(calls[0]["index"] < calls[1]["index"] < restarts[0][0] < calls[2]["index"],
            "native receipts do not span the restart")
    steps = [row for row in rows if row["kind"] == "EXPECT_BFT_STEP"]
    require(len(steps) == 4, "missing engine observations")
    for row, target in zip(steps, (1, 2, 4, 4)):
        require(row["accepted"] is True and not row["should_fail"]
                and re.fullmatch(rf"BFT step: expected {target}\.0 step 255, the engine is at {target}\.0 \w+",
                                 row["message"] or "") is not None, "engine height differs from the selected schedule")
    order = [steps[0]["index"], calls[0]["index"], steps[1]["index"], steps[2]["index"],
             calls[1]["index"], restarts[0][0], steps[3]["index"], calls[2]["index"]]
    require(order == sorted(set(order)), "native service and engine observations are out of order")
    clean = re.sub(r"\x1b\[[0-9;]*m", "", log)
    decisions = re.findall(rf"^ +P +LOAD_POS \(({HASH}), snapshot: ({HASH}),", clean, re.M)
    require(len(decisions) == 3 and decisions[0][0] == block and len({h for h, _ in decisions}) == 3,
            "missing ordered decision admissions")
    tip = decisions[-1][0]
    tips = [row for row in rows if row["kind"] == "EXPECT_POS_CHAIN_LENGTH"]
    require(len(tips) == 3 and all(row["accepted"] is True and row["message"] ==
            f"PoS chain length: expected 4, actually 4; tip expected {tip}, actually {tip}" for row in tips),
            "applied decision tip differs before or after reopen")
    history_rows = history(capture["BFT_FINALITY_TRACE"], require_decision=False)
    require(sum(row["boot"] for row in history_rows) == 2
            and history_rows[-1]["snapshot"] == decisions[-1][1], "writer history differs from the restarted fixture")
    return len(bytes.fromhex(expected))


def controls(capture):
    bad = dict(capture)
    rows = [json.loads(line) for line in bad["timing"].splitlines()]
    native = [row for row in rows if row.get("kind") == "NATIVE_BFT_REQUEST"]
    first = native[0]["message"]
    wrong_byte = first[:-2] + ("00" if first[-2:] != "00" else "01")
    for label, index, message in (
        ("wrong received decision", 0, wrong_byte),
        ("stale session after reopen", 2, native[2]["message"].replace(
            re.search(r"session ([0-9a-f]{128})", native[2]["message"])[1],
            re.search(r"session ([0-9a-f]{128})", first)[1])),
    ):
        original = native[index]["message"]
        native[index]["message"] = message
        bad["timing"] = "\n".join(json.dumps(row) for row in rows) + "\n"
        try:
            project(bad)
        except ValueError:
            print(label + ": rejected")
        else:
            raise ValueError("accepted control: " + label)
        finally:
            native[index]["message"] = original


    lines = capture["timing"].splitlines()
    omitted = next(i for i, line in enumerate(lines)
                   if json.loads(line).get("kind") == "NATIVE_BFT_REQUEST")
    bad = dict(capture, timing="\n".join(lines[:omitted] + lines[omitted + 1:]) + "\n")
    try:
        project(bad)
    except ValueError:
        print("missing native receipt: rejected")
    else:
        raise ValueError("accepted a missing native receipt")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    keys = ("BFT_FINALITY_TRACE", "log", "timing")
    if args.capture:
        capture = {key: (args.capture / (key + ".txt")).read_text() for key in keys}
    else:
        capture = scene(CASE, "BFT_FINALITY_TRACE", capture_log=True, run_id="native_archive")
    if args.output:
        args.output.mkdir(parents=True, exist_ok=True)
        for key, text in capture.items():
            (args.output / (key + ".txt")).write_text(text)
    size = project(capture)
    controls(capture)
    print(f"Matched three native STP receipts of {size} exact decision bytes across advance and reopen")


if __name__ == "__main__":
    main()
