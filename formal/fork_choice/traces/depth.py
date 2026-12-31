"""#79 vs #556. Check the rollback edge without choosing a full-node halt policy."""

import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
MODELS = HERE.parent / "models"
SPEC = HERE.parents[1] / "consensus/spec/Finality.tla"
sys.path.insert(0, str(SPEC.parent.parent))
from checks import expect, scene, tla, tlc
from participation import HASH, history, participation_rows
from replay import transitions

SCENE = "pow_reorg_limit_is_independent_of_bft_conflict"
LIMIT = 1000  # MAX_BLOCK_REORG_HEIGHT
TIP = 150 + LIMIT  # The incumbent's height when both late discoveries arrive.
ROWS = TIP + 1 + LIMIT + 1  # The incumbent, the early fork's first block, the eligible branch.


def model():
    result = tlc(MODELS / "Depth.tla", MODELS / "Depth.cfg", SPEC)
    expect(result, "independent rollback, finality and BFT evidence", states=112)


def node(data):
    rows = transitions(data["FORK_TRACE"], "F2")
    events = history(data["BFT_FINALITY_TRACE"])
    commits = [e for e in events if e["commit"]]
    loads = re.findall(rf" P +LOAD_POW \((\d+) - ({HASH}), parent: ({HASH})\)(?: \[ (\w+) \])?",
                       data["log"])
    if (len(rows) != ROWS or len(loads) != ROWS + 2
            or [(c, p) for _, c, p, flag in loads if not flag] != [tuple(e["args"][:2]) for e in commits]
            or 'EXPECT_REJECTION_REASON ("OrphanedBlock")' not in data["log"]):
        raise ValueError("missing PoW loads, rejection or admissions")
    for row, event in zip(rows, commits, strict=True):
        if (row["limit"] != LIMIT or event["limit"] != LIMIT or event["args"][0] != row["incoming"][-1]
                or event["best"][-1] != row["selected"] or event["before"] != row["before"]):
            raise ValueError("writer histories disagree")
    last = rows[-1]
    old, new = last["old"], last["incoming"]
    early = rows[151]["incoming"]
    if (len(old) != TIP + 1 or len(new) != TIP + 2 or len(early) != 151 or early[:-1] != old[:150]
            or early[-1] == old[150] or old[:151] != new[:151] or old[151] == new[151]
            or last["selected"] != new[-1] or last["newWork"] <= last["oldWork"]
            or rows[-2]["selected"] != old[-1] or rows[-2]["newWork"] != rows[-2]["oldWork"]):
        raise ValueError("missing switch at the limit with a competing fork at 149")
    attempts = [(i, int(h), parent, flag) for i, (h, _, parent, flag) in enumerate(loads) if flag]
    if attempts != [(TIP + 1, 151, early[-1], "SHOULD_DEFER"), (TIP + 2, 150, old[149], "SHOULD_FAIL")]:
        raise ValueError("expected both discoveries beyond the rollback limit")
    if (any(e["stopped"] or e["suspended"] or e["record"] != "-" or "Stop" in e["outputs"] for e in events)
            or any(e["fin"] != old[100] or e["path"] != old[:101] for e in commits[148:])):
        raise ValueError("a shared decided snapshot must not trigger B4")

    # The complete streams above establish coverage. Replay the side
    # admission, both sides of the edge, tie and switch through F2 and B4.
    points = (151, TIP - 1, TIP, TIP + 1, ROWS - 2, ROWS - 1)
    b4 = {r["sequence"]: r for r in participation_rows(data["BFT_FINALITY_TRACE"], "B4")}
    for rule, module, samples in (
            ("F2", "TransitionReplay", [rows[i] for i in points]),
            ("B4", "ParticipationReplay", [b4[commits[i]["sequence"]] for i in points])):
        result = tlc(HERE / f"{module}.tla", HERE / f"{rule}.cfg", SPEC,
                     records=[tla(sample) for sample in samples])
        expect(result, f"node rollback boundary {rule}", states=len(points))


if __name__ == "__main__":
    if sys.argv[1:] == ["--model"]:
        model()
    elif sys.argv[1:] == ["--node"]:
        node(scene(SCENE, "FORK_TRACE", "BFT_FINALITY_TRACE", capture_log=True))
    else:
        raise SystemExit("Use --model or --node")
