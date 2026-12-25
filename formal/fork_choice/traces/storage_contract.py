"""Compare every L2 probe in crosslink_fin_survives_restarts with the binary test log."""

import argparse
import json
from pathlib import Path
import re

from harness_observations import ordered_observations
from replay import storage_rows


TEST = "crosslink_fin_survives_restarts"
HASH = "[0-9a-f]{64}"


def storage_expectations(log):
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    blocks = {key: f"{height}:{key}" for height, key in re.findall(
        r"^ +P +LOAD_POW \(([0-9]+) - ([0-9a-f]{64}),", output, re.M)}
    snapshots = re.findall(r"^ +P +LOAD_POS \([0-9a-f]{64}, snapshot: ([0-9a-f]{64}),", output, re.M)
    tips = re.findall(r"^ +P +EXPECT_FINALIZED_TIP \(([0-9a-f]{64})\)$", output, re.M)
    restarts = re.findall(r"^RESTART at instruction \d+: (\w+)$", output, re.M)
    if (len(set(snapshots)) != 3 or len(snapshots) != 3 or tips != [snapshots[-1]] * 3
            or restarts != ["aborting", "exiting"] or not set(snapshots) <= blocks.keys()):
        raise ValueError("missing expected finality advances, tip checks or restarts")
    return [blocks[key] for key in snapshots]


def harness_effects(timing, log):
    """Observe one actual finalized-tip read in each process lifetime."""
    expected_tip = storage_expectations(log)[-1]
    instructions, restarts = ordered_observations(timing, log, TEST)
    if [mode for _, mode in restarts] != ["aborting", "exiting"]:
        raise ValueError("expected abort and exit in that order")
    tip_reads = []
    for row in instructions:
        if row["kind"] != "EXPECT_FINALIZED_TIP":
            continue
        match = re.fullmatch(
            rf'finalized tip: expected Some\(block::Hash\("({HASH})"\)\), '
            rf'actually Some\(\(([0-9]+), block::Hash\("({HASH})"\)\)\)',
            row.get("message") or "",
        )
        if (row["accepted"] is not True or row["should_fail"] is not False
                or match is None or match[1] != match[3]
                or f"{match[2]}:{match[3]}" != expected_tip):
            raise ValueError("finalized tip read differs from the expected durable marker")
        tip_reads.append(row["index"])
    if (len(tip_reads) != 3
            or not tip_reads[0] < restarts[0][0] < tip_reads[1] < restarts[1][0] < tip_reads[2]):
        raise ValueError("expected one successful finalized-tip read per lifetime")
    if sum(row["kind"] == "LOAD_POS" and row["accepted"] is True
           for row in instructions if row["index"] < tip_reads[0]) != 3:
        raise ValueError("missing three independently accepted decisions before the first tip read")
    return restarts, expected_tip, [
        (row["index"], row["kind"], row["accepted"], row["should_fail"])
        for row in instructions
    ]


def storage_contract(trace, log, timing=None):
    markers = storage_expectations(log)
    if timing is not None:
        harness_effects(timing, log)

    # The fixture advances once per snapshot. The contract checks coverage and
    # identity. TLC independently checks whether the write was durable in time.
    expected = [("Load", "-")]
    for marker in markers:
        expected.extend((event, marker) for event in ("Write", "Cache", "Notify"))
    expected.extend((event, markers[-1]) for event in ("Load", "Cache", "Notify") * 2)
    actual = [("Write" if r["event"] in {"Written", "Synced"} else r["event"], r["marker"])
              for r in storage_rows(trace)]
    if actual != expected:
        raise ValueError("storage trace differs from expected database, cache or watch observations")
    print("Matched three advances and two restart publications to the harness.")


def compare_modes(on, off, failed):
    for (_, timing), mode in zip((on, off, failed), ("on", "off", "open-failure"), strict=True):
        rows = timing.splitlines()
        if not rows or json.loads(rows[-1]).get("run") != f"l2-restart-trace-{mode}":
            raise ValueError(f"missing evidence for recorder mode {mode}")
    outcomes = [harness_effects(timing, log) for log, timing in (on, off, failed)]
    if not outcomes[0] == outcomes[1] == outcomes[2]:
        raise ValueError("finality reads or instruction outcomes changed with recorder mode")
    if failed[0].count("cannot open finality trace") != 3:
        raise ValueError("expected one recorder-open failure per lifetime")
    print("Matched finalized-tip reads, instruction verdicts and restarts across recorder modes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--compare-modes", action="store_true")
    args = parser.parse_args()
    expected = (6,) if args.compare_modes else (2, 3)
    if len(args.inputs) not in expected:
        parser.error(
            "expected TRACE LOG [TIMING] or --compare-modes "
            "ON_LOG ON_TIMING OFF_LOG OFF_TIMING FAIL_LOG FAIL_TIMING"
        )
    contents = [path.read_text() for path in args.inputs]
    if args.compare_modes:
        compare_modes(contents[:2], contents[2:4], contents[4:])
    else:
        storage_contract(*contents)
