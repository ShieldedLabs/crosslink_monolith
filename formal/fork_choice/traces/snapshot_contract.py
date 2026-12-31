"""Match B1 inputs to the harness without relying on its snapshot accessor."""

import argparse
from pathlib import Path
import re

from replay import snapshot_rows


def check_readers(rows):
    for row in rows:
        identity = (row["publishedTFC"], row["publishedSnapshot"])
        if (identity != (row["tfc"], row["firstParent"])
                or row["chainSnapshot"] != row["firstParent"]):
            raise ValueError(f"snapshot reader differs from the held TFC at trace line {row['sequence']}")


def harness_output(log):
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    instructions = list(re.finditer(r"^ +([PF]) +(.+)$", output, re.M))
    if not instructions or any(instruction[1] != "P" for instruction in instructions):
        raise ValueError("missing or unsuccessful harness instructions")
    return output, instructions


def compare_snapshot_modes(enabled, disabled, failed):
    captures = [harness_output(log) for log in (enabled, disabled, failed)]
    outcomes = [[instruction[2] for instruction in instructions] for _, instructions in captures]
    if outcomes[0] != outcomes[1] or outcomes[0] != outcomes[2]:
        raise ValueError("harness outcomes differ across snapshot recorder modes")
    warning = "cannot start BFT snapshot trace"
    lifetimes = 1 + sum(row.startswith("RESTART ") for row in outcomes[0])
    if (captures[0][0].count(warning) or captures[1][0].count(warning)
            or captures[2][0].count(warning) != lifetimes):
        raise ValueError("missing or unexpected snapshot recorder open failure")
    print(f"Matched {len(outcomes[0])} passing instructions across three snapshot recorder modes.")


def snapshot_contract(trace, log, scene):
    rows = snapshot_rows(trace)
    output, instructions = harness_output(log)
    restart_steps = [(index, instruction) for index, instruction in enumerate(instructions)
                     if instruction[2].startswith("RESTART ")]
    actual_restarts = re.findall(r"^RESTART at instruction (\d+): (\w+)$", output, re.M)
    modes = {"RESTART (abort)": "aborting", "RESTART (exit)": "exiting"}
    if actual_restarts != [(str(index), modes.get(step[2])) for index, step in restart_steps]:
        raise ValueError("restart execution differs from the ordered instruction summary")
    restarts = [step for _, step in restart_steps]
    edges = list(re.finditer(
        r"^ +P +LOAD_POW \((\d+) - ([0-9a-f]{64}), parent: ([0-9a-f]{64})\)$", output, re.M))
    parents = {}
    for edge in edges:
        first = parents.setdefault(edge[2], edge)
        if first.groups() != edge.groups():
            raise ValueError("conflicting PoW header admissions")
    if scene == "bootstrap":
        params = list(re.finditer(
            r"^ +P +SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
            r"finality_offset: (\d+) \}, roster \d+\)$", output, re.M))
        decision = re.search(r"^ +P +EXPECT_BFT_STEP \(2\.0 step \d+\)$", output, re.M)
        if (len(params) != 1 or restarts or not edges or decision is None
                or not params[0].start() < edges[0].start() <= edges[-1].start() < decision.start()):
            raise ValueError("missing chain-derived genesis or first Tenderlink decision")
        h0, roster_offset, finality_offset = map(int, params[0].groups())
        h1, h2 = h0 + roster_offset, h0 + finality_offset
        blocks = {int(edge[1]): edge[2] for edge in edges}
        if (len(edges) != h2
                or any(int(edge[1]) != height for height, edge in enumerate(edges, 1))
                or any(previous[2] != current[3] for previous, current in zip(edges, edges[1:]))
                or [r["event"] for r in rows] != ["Applied", "Applied"]
                or rows[0]["firstParent"] != blocks.get(h1)
                or rows[0]["tfc"] == rows[1]["tfc"]):
            raise ValueError("missing activation or wrong roster ancestor")
        proposals = re.findall(
            r"^BFT_SNAPSHOT_HARNESS_PROPOSAL 1\.0 ([0-9a-f]{64}) ([0-9a-f]{64})$", output, re.M)
        if (len(proposals) != 1 or proposals[0][1] not in parents
                or (rows[1]["tfc"], rows[1]["firstParent"]) != (
                    proposals[0][0], parents[proposals[0][1]][3])):
            raise ValueError("first voted snapshot differs from the outbound proposal")
        check_readers(rows)
        print("Matched the genesis parent to h1 and the first voted snapshot to the outbound proposal.")
        return

    # These scenarios load all carried headers as PoW blocks. Resolve the
    # parent of each first header directly from the independent LOAD_POW edges.
    loads = list(re.finditer(
        r"^ +P +LOAD_POS \(([0-9a-f]{64}), snapshot: [0-9a-f]{64}, "
        r"hdrs: \[([0-9a-f]{64}) \.\. [0-9a-f]{64}\]\)$", output, re.M))
    if (len(loads) != (3 if scene == "restart" else 4)
            or len({load[1] for load in loads}) != len(loads)
            or any(load[2] not in parents or parents[load[2]].start() >= load.start() for load in loads)):
        raise ValueError("missing, duplicate or out-of-order decisions or first-header edges")
    inputs = [(load[1], parents[load[2]][3]) for load in loads]
    last = inputs[-1][1]
    events = ["Applied"]
    if scene == "fork":
        if restarts or not re.search(
            rf"^ +P +EXPECT_POW_BLOCK_FINALITY \({last} => Some\(CantBeFinalized\)\)$",
            output[loads[-1].end():], re.M,
        ):
            raise ValueError("missing decision off the best chain")
    elif scene in ("restart", "drop"):
        if ([restart[2] for restart in restarts] != ["RESTART (abort)", "RESTART (exit)"]
                or loads[-1].start() >= restarts[0].start()):
            raise ValueError("expected an abort and a normal exit after the imported decisions")
        if scene == "drop":
            drops = list(re.finditer(rf"^ +P +EXPECT_BFT_DROPPED \(true over {last}\)$", output, re.M))
            if len(drops) != 3 or not (
                loads[-1].start() < drops[0].start() < restarts[0].start()
                < drops[1].start() < restarts[1].start() < drops[2].start()
            ):
                raise ValueError("missing dropped BFT marker across restart")
        events.extend(["Dropped" if scene == "drop" else "Restored"] * len(restarts))
    else:
        raise ValueError("unknown snapshot scenario")

    expected = [(run, event, tfc, parent) for run, event in enumerate(events, 1)
                for tfc, parent in inputs]
    actual = [(r["run"], r["event"], r["tfc"], r["firstParent"]) for r in rows]
    if actual != expected:
        raise ValueError("BFT publication order, TFC or first parent differs from the harness")
    check_readers(rows)
    print(f"Matched {len(rows)} publications to {len(inputs)} TFCs and {len(restarts)} restarts.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("log", type=Path)
    parser.add_argument("scene", choices=("bootstrap", "fork", "restart", "drop"))
    parser.add_argument("--recorder-controls", type=Path, nargs=2, metavar=("DISABLED", "OPEN_FAILED"))
    args = parser.parse_args()
    log = args.log.read_text()
    snapshot_contract(args.trace.read_text(), log, args.scene)
    if args.recorder_controls:
        disabled, failed = args.recorder_controls
        compare_snapshot_modes(log, disabled.read_text(), failed.read_text())
