"""Compare the writer hook to the binary harness's independently printed instructions."""

import argparse
import json
from pathlib import Path
import re

from harness_observations import ordered_observations
from replay import fork_capture, observations

HASH = "[0-9a-f]{64}"
AUDITED_SCENE = "crosslink_finality_diagram_2_benign_reorg"


def pow_loads(log):
    return re.findall(rf"^ +P +LOAD_POW \(([0-9]+) - ({HASH}), parent: ({HASH})\)$",
                      re.sub(r"\x1b\[[0-9;]*m", "", log), re.M)


def check_admissions(trace, log):
    # These scenes use plain LOAD_POW for every successful admission.
    # Rejected and deferred instructions have a trailing flag list and are excluded.
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    admitted = pow_loads(output)
    # Bonded setup and scene P1 submit the same block. Only the first commits.
    admitted = list(dict.fromkeys(admitted))
    rows = [line.split() for line in fork_capture(trace).splitlines()[1:]]
    if not admitted or not rows or rows[0][:3] != ["1", "Initial", "0"]:
        raise ValueError("missing genesis observation or successful harness loads")
    if rows[0][3] != admitted[0][2]:
        raise ValueError("initial tip differs from first parent")
    commits = [tuple(row[2:5]) for row in rows[1:] if row[1] == "Commit"]
    if commits != admitted or len(rows) != len(admitted) + 1:
        raise ValueError("admission count, order or block identities differ")
    return output, rows, commits


def activation_contract(trace, log):
    """Obtain bootstrap heights from the independent binary test instructions."""
    output, rows, commits = check_admissions(trace, log)
    settings = re.findall(
        r"^ +P +SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
        r"finality_offset: (\d+) \}, roster \d+\)$", output, re.M)
    if len(settings) != 1:
        raise ValueError("expected one FromChain bootstrap configuration")
    h0, roster_offset, finality_offset = map(int, settings[0])
    h1, h2 = h0 + roster_offset, h0 + finality_offset
    # This scene loads a single chain up to h2 without any pointers.
    if len(commits) != h2 or any(
        row[2] != str(i) or row[4] != rows[i-1][3] or row[5:7] != row[2:4] or row[-1] != "-"
        for i, row in enumerate(rows[1:], 1)
    ):
        raise ValueError("expected an unbroken sequence of selected tips through h2")
    print(f"Matched {len(commits)} admissions, h1={h1}, h2={h2}.")
    return h1, h2


def writer_effects(log, timing):
    instructions, restarts = ordered_observations(timing, log, AUDITED_SCENE)
    if restarts:
        raise ValueError("the writer audit requires one node lifetime")
    loads = [row for row in instructions if row["kind"] == "LOAD_POW"]
    submissions = pow_loads(log)
    if not loads or len(loads) != len(submissions) or any(
            row["accepted"] is not True or row["should_fail"]
            or row.get("height") != int(load[0])
            for row, load in zip(loads, submissions, strict=True)):
        raise ValueError("submitted blocks differ from the completed writer workload")

    readers = {}
    for row in instructions:
        kind = row["kind"]
        if kind == "EXPECT_POW_TIP":
            match = re.fullmatch(
                rf'PoW tip: expected Some\(block::Hash\("({HASH})"\)\), actually ({HASH}) @ (\d+)',
                row["message"] or "")
            height, key = (match[3], match[2]) if match else (None, None)
        elif kind == "EXPECT_FINALIZED_TIP":
            match = re.fullmatch(
                rf'finalized tip: expected Some\(block::Hash\("({HASH})"\)\), '
                rf'actually Some\(\((\d+), block::Hash\("({HASH})"\)\)\)',
                row["message"] or "")
            height, key = (match[2], match[3]) if match else (None, None)
        else:
            continue
        if (match is None or match[1] != key or kind in readers or row["accepted"] is not True
                or row["should_fail"] or row["index"] <= loads[-1]["index"]):
            raise ValueError(f"missing independent terminal read for {kind}")
        readers[kind] = (height, key)
    if set(readers) != {"EXPECT_POW_TIP", "EXPECT_FINALIZED_TIP"}:
        raise ValueError("expected actual best and finalized-tip reads")
    return readers, submissions, [
        (row["index"], row["kind"], row["accepted"], row["should_fail"])
        for row in instructions
    ]


def contract(trace, log, series=False, timing=None):
    output, rows, commits = check_admissions(trace, log)
    if timing is not None:
        observations(trace)
        readers, _, _ = writer_effects(log, timing)
        if (tuple(rows[-1][5:7]) != readers["EXPECT_POW_TIP"]
                or tuple(rows[-1][7:9]) != readers["EXPECT_FINALIZED_TIP"]):
            raise ValueError("writer tip or marker differs from the actual terminal read")
    if trace.startswith(("ForkChoice 2\n", "ForkChoice 4\n")):
        loaded = re.findall(r"^ +P +LOAD_POS \([0-9a-f]{64}, snapshot: ([0-9a-f]{64}),", output, re.M)
        cited = {row[-1] for row in rows[1:] if row[-1] != "-"}
        if not cited or not cited <= set(loaded):
            raise ValueError("expected snapshots from the harness's loaded certificates")
        if series:
            # Basic finality loads six decisions and extends best once per decision.
            # Each extension both cites and finalizes the newly loaded snapshot.
            finalized = re.findall(
                r"^ +P +EXPECT_POW_BLOCK_FINALITY \(([0-9a-f]{64}) => Some\(Finalized\)\)$", output, re.M)
            if (len(loaded) != 6 or not finalized or finalized[-1] != loaded[-1]
                    or [r[-1] for r in rows[-6:]] != loaded
                    or [r[8] for r in rows[-6:]] != loaded
                    or any(r[3] != r[6] for r in rows[-6:])):
                raise ValueError("expected six selected tips citing and finalizing successive decisions")
            print(f"Matched {len(commits)} admissions and six successive finality updates.")
            return
    for instruction, index in [("EXPECT_POW_TIP", 6), ("EXPECT_FINALIZED_TIP", 8)]:
        expected = re.findall(rf"^ +P +{instruction} \(([0-9a-f]{{64}})\)$", output, re.M)
        if expected != [rows[-1][index]]:
            raise ValueError(f"last writer observation disagrees with {instruction}")
    print(f"Matched {len(commits)} admitted blocks and both terminal hashes.")


def compare_modes(on, off, failed):
    witness = []
    for (log, timing), mode in zip((on, off, failed), ("on", "off", "open-failure"), strict=True):
        if not timing or json.loads(timing.splitlines()[-1]).get("run") != f"fork-writer-trace-{mode}":
            raise ValueError(f"missing evidence for writer recorder mode {mode}")
        witness.append(writer_effects(log, timing))
    if not witness[0] == witness[1] == witness[2]:
        raise ValueError("writer workload, verdict or tip changed with recorder mode")
    if failed[0].count("cannot start fork trace") != 1:
        raise ValueError("missing writer recorder-open failure")
    print("Matched writer admissions and terminal state reads across recorder modes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("inputs", nargs="+", type=Path)
    parser.add_argument("--series", action="store_true")
    parser.add_argument("--harness", type=Path)
    parser.add_argument("--compare-modes", action="store_true")
    args = parser.parse_args()
    if len(args.inputs) != (6 if args.compare_modes else 2):
        parser.error("expected TRACE LOG or --compare-modes ON_LOG ON_TIMING OFF_LOG OFF_TIMING FAIL_LOG FAIL_TIMING")
    contents = [path.read_text() for path in args.inputs]
    if args.compare_modes:
        compare_modes(contents[:2], contents[2:4], contents[4:])
    else:
        contract(*contents, series=args.series, timing=args.harness.read_text() if args.harness else None)
