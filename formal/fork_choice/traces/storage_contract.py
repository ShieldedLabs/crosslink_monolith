"""Compare every L2 probe in crosslink_fin_survives_restarts with the binary test log."""

import argparse
import json
from pathlib import Path
import re

from harness_observations import ordered_observations
from participation import PREFIX_TEST
from replay import storage_rows
from snapshot_contract import harness_output


TEST = "crosslink_fin_survives_restarts"
DELAYED_WATCH_TEST = "crosslink_delayed_fin_watch_reports_latest_marker_across_restart"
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


def watch_harness_effects(timing, log, delayed=False):
    """Match actual cache/watch reads to two ordered advances in the decided-prefix scene."""
    _, summary = harness_output(log)
    test = DELAYED_WATCH_TEST if delayed else PREFIX_TEST
    instructions, restarts = ordered_observations(timing, log, test)
    if ([mode for _, mode in restarts] != (["aborting"] if delayed else [])
            or len(instructions) + len(restarts) != len(summary)):
        raise ValueError("FIN watch fixture has unexpected lifetimes or instructions")
    for index, mode in restarts:
        if summary[index][2] != "RESTART (abort)":
            raise ValueError("FIN watch restart differs from the instruction summary")
    blocks = {}
    decisions, accepted, deferred, cache, watch = [], [], [], [], []
    for row in instructions:
        i, kind, message = row["index"], row["kind"], row["message"]
        printed = summary[i]
        if kind != printed[2].partition(" ")[0]:
            raise ValueError(f"instruction kind at {i} differs from the FIN watch summary")
        if kind == "LOAD_POW":
            if row["accepted"] is True and message == "accepted: PoW ingest ok":
                edge = re.fullmatch(rf"LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)", printed[2])
                if edge is None or edge[2] in blocks:
                    raise ValueError("missing or duplicate admitted PoW edge")
                blocks[edge[2]] = int(edge[1]), edge[3]
                accepted.append(i)
            elif row["accepted"] is False and (message or "").startswith("pending: "):
                deferred.append(i)
            else:
                raise ValueError("unexpected PoW outcome in FIN watch fixture")
        elif kind == "LOAD_POS":
            proof = re.fullmatch(rf"LOAD_POS \(({HASH}), snapshot: {HASH}, hdrs: \[({HASH}) \.\. {HASH}\]\)", printed[2])
            if row["accepted"] is not True or message != "accepted: PoS force feed ok" or proof is None:
                raise ValueError("missing admitted TFC in FIN watch fixture")
            header = blocks.get(proof[2])
            if header is None or header[1] not in blocks:
                raise ValueError("admitted TFC did not name an independently loaded snapshot")
            decisions.append((i, proof[1], header[1]))
        elif kind in ("EXPECT_FINALIZED_TIP", "FIN_WATCH"):
            if row["accepted"] is not True or row["should_fail"] is not False:
                raise ValueError("missing successful independent marker read")
            if kind == "FIN_WATCH":
                watch.append((i, message))
            else:
                tip = re.fullmatch(
                    rf'finalized tip: expected .+, actually (?:None|Some\(\((\d+), block::Hash\("({HASH})"\)\)\))',
                    message or "",
                )
                if tip is None:
                    raise ValueError("missing exact cache marker")
                cache.append((i, "-" if tip[1] is None else f"{tip[1]}:{tip[2]}"))

    if (len(decisions) != 4 or len({decision[1] for decision in decisions}) != 4 or len(accepted) < 2
            or len(deferred) != 1 or len(cache) != (5 if delayed else 4)
            or len(watch) != (4 if delayed else 5)):
        raise ValueError("missing decisions, admissions, cache reads or watch reads")
    common, decided = (decision[2] for decision in decisions[-2:])
    if blocks[common][0] >= blocks[decided][0]:
        raise ValueError("expected two increasing finalized markers")
    first, second = (f"{blocks[key][0]}:{key}" for key in (common, decided))
    expected_cache = ["-", first, second, second] + ([second] if delayed else [])
    if [marker for _, marker in cache] != expected_cache:
        raise ValueError("cache marker differs from the independently admitted snapshot")
    expected_watch = [
        "fin watch: subscribed marker -", "fin watch: changed false, marker -",
        *([] if delayed else [f"fin watch: changed true, marker {first}"]),
        f"fin watch: changed true, marker {second}",
        f"fin watch: changed false, marker {second}",
    ]
    if [message for _, message in watch] != expected_watch:
        raise ValueError("watch marker differs from the independently admitted snapshot")
    first_advance = [i for i in accepted if watch[1][0] < i < cache[1][0]]
    boundaries = [
        watch[0][0], decisions[-1][0], cache[0][0], watch[1][0],
        *first_advance, cache[1][0],
        *([] if delayed else [watch[2][0]]),
        accepted[-1], cache[2][0], watch[-2][0], deferred[0], cache[3][0], watch[-1][0],
        *([restarts[0][0], cache[4][0]] if delayed else []),
    ]
    paired_reads = [(cache[0][0], watch[1][0]), (cache[2][0], watch[-2][0]),
                    (cache[3][0], watch[-1][0])]
    if not delayed:
        paired_reads.append((cache[1][0], watch[2][0]))
    if (len(first_advance) != 1 or boundaries != sorted(set(boundaries))
            or any(left < i < right for left, right in paired_reads for i in accepted)):
        raise ValueError("watch and cache reads do not bracket the admitted advances and deferred block")
    return (first, second), [
        (row["index"], row["kind"], row["accepted"], row["should_fail"], row["message"])
        for row in instructions
    ]


def storage_watch_contract(trace, log, timing, delayed=False):
    markers, _ = watch_harness_effects(timing, log, delayed)
    expected = [("Load", "-")]
    for marker in markers:
        expected.extend((event, marker) for event in ("Synced", "Cache", "Notify"))
    if delayed:
        expected.extend((event, markers[-1]) for event in ("Load", "Cache", "Notify"))
    if [(r["event"], r["marker"]) for r in storage_rows(trace)] != expected:
        raise ValueError("FIN trace differs from the cache reads and live subscription")
    print("Matched two synced markers to the cache and live subscription, with both quiet boundaries.")


def compare_watch_modes(on, off, failed, delayed=False):
    outcomes = []
    for (log, timing), mode in zip((on, off, failed), ("on", "off", "open-failure"), strict=True):
        rows = timing.splitlines()
        if not rows or json.loads(rows[-1]).get("run") != f"l2-{'delayed-' if delayed else ''}watch-trace-{mode}":
            raise ValueError(f"missing FIN watch evidence for recorder mode {mode}")
        if log.count("cannot open finality trace") != ((2 if delayed else 1) if mode == "open-failure" else 0):
            raise ValueError(f"unexpected recorder-open diagnostics with FIN watch mode {mode}")
        outcomes.append(watch_harness_effects(timing, log, delayed))
    if not outcomes[0] == outcomes[1] == outcomes[2]:
        raise ValueError("live FIN watch effects changed with recorder mode")
    print("Matched the actual watch and cache reads across all three recorder modes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--compare-modes", action="store_true")
    parser.add_argument("--watch", action="store_true")
    parser.add_argument("--delayed-watch", action="store_true")
    args = parser.parse_args()
    args.watch = args.watch or args.delayed_watch
    expected = (6,) if args.compare_modes else ((3,) if args.watch else (2, 3))
    if len(args.inputs) not in expected:
        parser.error(
            "expected TRACE LOG [TIMING] or --compare-modes "
            "ON_LOG ON_TIMING OFF_LOG OFF_TIMING FAIL_LOG FAIL_TIMING"
        )
    contents = [path.read_text() for path in args.inputs]
    if args.compare_modes:
        compare = compare_watch_modes if args.watch else compare_modes
        if args.watch:
            compare(contents[:2], contents[2:4], contents[4:], delayed=args.delayed_watch)
        else:
            compare(contents[:2], contents[2:4], contents[4:])
    elif args.watch:
        storage_watch_contract(*contents, delayed=args.delayed_watch)
    else:
        storage_contract(*contents)
