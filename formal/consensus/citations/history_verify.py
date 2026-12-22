"""FC-S021 bounded model, node traces, and negative controls."""
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from checks import expect, scene, tlc
from citations.history_check import check

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec" / "PointerHistory.tla"
SCENES = (
    "pointer_histories_across_reorg_and_restart",
    "pointer_histories_genesis_proposal_and_skip",
    "pointer_histories_repeat_the_parents_certificate",
)

def model():
    expect(tlc(HERE / "HistoryModel.tla", HERE / "HistoryModel.cfg", SPEC), "pointer histories", states=4)

def nodes():
    for name in SCENES:
        rows = scene(name, "FP_HISTORY_TRACE")["FP_HISTORY_TRACE"]
        n = check(rows)
        print(name, n, "accepted or restored observations", flush=True)

def controls():
    rows = scene(SCENES[0], "FP_HISTORY_TRACE")["FP_HISTORY_TRACE"]
    lines = rows.splitlines()
    item = next(i for i, line in enumerate(lines) if line.startswith("PoW ") and line.split()[8] == "1")
    parts = lines[item].split()
    for label, index, substitute in (
        ("history root", 10, "00" * 32),
        ("ZIP 244 commitment", 13, "00" * 32),
        ("signed certificate", 6, "00" * 32),
    ):
        changed = parts.copy()
        changed[index] = substitute
        mutated = lines.copy()
        mutated[item] = " ".join(changed)
        try:
            check("\n".join(mutated) + "\n")
        except ValueError:
            print(label, "mutation rejected", flush=True)
        else:
            raise AssertionError(label + " mutation passed")

if __name__ == "__main__":
    mode = sys.argv[1] if len(sys.argv) > 1 else "all"
    if mode in ("all", "--model-only"): model()
    if mode in ("all", "--node-only"): nodes()
    if mode in ("all", "--controls-only"): controls()
