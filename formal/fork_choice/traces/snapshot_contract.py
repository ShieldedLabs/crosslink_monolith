"""Match B1 inputs to the harness without relying on its snapshot accessor."""

from pathlib import Path
import re
import sys

from replay import snapshot_rows


def snapshot_contract(trace, log, scene):
    rows = snapshot_rows(trace)
    output = re.sub(r"\x1b\[[0-9;]*m", "", log)
    edges = re.findall(
        r"^ +P +LOAD_POW \((\d+) - ([0-9a-f]{64}), parent: ([0-9a-f]{64})\)$", output, re.M)
    restarts = re.findall(r"^RESTART at instruction \d+: (\w+)$", output, re.M)
    if scene == "bootstrap":
        params = re.findall(
            r"^ +P +SET_PARAMS \(\d+ FromChain \{ activation_height: (\d+), roster_offset: (\d+), "
            r"finality_offset: (\d+) \}, roster \d+\)$", output, re.M)
        if len(params) != 1 or restarts or "EXPECT_BFT_STEP (2.0 " not in output:
            raise ValueError("missing chain-derived genesis or first Tenderlink decision")
        h0, roster_offset, finality_offset = map(int, params[0])
        h1, h2 = h0 + roster_offset, h0 + finality_offset
        blocks = {int(height): child for height, child, _ in edges}
        if (len(edges) != h2 or set(blocks) != set(range(1, h2 + 1))
                or [r["event"] for r in rows] != ["Applied", "Applied"]
                or rows[0]["firstParent"] != blocks.get(h1)
                or rows[1]["firstParent"] not in blocks.values()):
            raise ValueError("missing activation, wrong roster ancestor or unknown snapshot")
        print("Matched the genesis parent to h1 and observed the first voted decision.")
        return

    # These scenarios load all carried headers as PoW blocks. Resolve the
    # parent of each first header directly from the independent LOAD_POW edges.
    parents = {child: parent for _, child, parent in edges}
    loads = re.findall(
        r"^ +P +LOAD_POS \(([0-9a-f]{64}), snapshot: [0-9a-f]{64}, "
        r"hdrs: \[([0-9a-f]{64}) \.\. [0-9a-f]{64}\]\)$", output, re.M)
    if len(loads) != (3 if scene == "restart" else 4) or any(h not in parents for _, h in loads):
        raise ValueError("missing decisions or first-header edges")
    inputs = [(tfc, parents[first]) for tfc, first in loads]
    last = inputs[-1][1]
    events = ["Applied"]
    if scene == "fork":
        if restarts or f"EXPECT_POW_BLOCK_FINALITY ({last} => Some(CantBeFinalized))" not in output:
            raise ValueError("missing decision off the best chain")
    elif scene == "restart":
        if restarts != ["aborting", "exiting"]:
            raise ValueError("expected an abort and a normal exit")
        events.extend(["Restored", "Restored"])
    elif scene == "drop":
        if restarts != ["aborting", "exiting"] or output.count(f"EXPECT_BFT_DROPPED (true over {last})") != 3:
            raise ValueError("missing dropped BFT marker across restart")
        events.extend(["Dropped", "Dropped"])
    else:
        raise ValueError("unknown snapshot scenario")

    expected = [(run, event, tfc, parent) for run, event in enumerate(events, 1)
                for tfc, parent in inputs]
    actual = [(r["run"], r["event"], r["tfc"], r["firstParent"]) for r in rows]
    if actual != expected:
        raise ValueError("BFT publication order, TFC or first parent differs from the harness")
    print(f"Matched {len(rows)} publications to {len(inputs)} TFCs and {len(restarts)} restarts.")


if __name__ == "__main__":
    snapshot_contract(Path(sys.argv[1]).read_text(), Path(sys.argv[2]).read_text(), sys.argv[3])
