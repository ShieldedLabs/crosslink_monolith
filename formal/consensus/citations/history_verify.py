"""FC-S021 bounded model, node traces, and negative controls."""
from pathlib import Path
import sys
import subprocess
import tempfile
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from checks import ROOT, expect, scene, tlc
from citations.history_check import check

# The fixtures use Zebra's standard regtest genesis, before any TFC citation.
REGTEST_GENESIS = "029f11d80ef9765602235e1bc9727e3eb6ba20839319f761fee920d63401e327"

HERE = Path(__file__).resolve().parent
SPEC = HERE.parent / "spec" / "PointerHistory.tla"
SCENES = (
    "pointer_histories_across_reorg_and_restart",
    "pointer_histories_genesis_proposal_and_skip",
    "pointer_histories_repeat_the_parents_certificate",
)

def model():
    subprocess.run([sys.executable, "-B", "-m", "unittest", "discover",
                    "-s", str(HERE), "-p", "test_history.py"], check=True)
    expect(tlc(HERE / "HistoryModel.tla", HERE / "HistoryModel.cfg", SPEC), "pointer histories", states=4)

def capture_history(name):
    rows = scene(name, "FP_HISTORY_TRACE")["FP_HISTORY_TRACE"]
    folder = ROOT / "zebra-crosslink/target"
    folder.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", dir=folder,
                                     prefix="fc-s021-" + name + "-", suffix=".trace",
                                     delete=False) as trace:
        trace.write(rows)
    print("Captured", name, trace.name, flush=True)
    return rows

def nodes(selected_scene=None):
    for name in (SCENES if selected_scene is None else (selected_scene,)):
        rows = capture_history(name)
        n = check(rows, genesis=REGTEST_GENESIS)
        print(name, n, "accepted or restored observations", flush=True)

def controls():
    rows = capture_history(SCENES[0])
    check(rows, genesis=REGTEST_GENESIS)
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
            check("\n".join(mutated) + "\n", genesis=REGTEST_GENESIS)
        except ValueError:
            print(label, "mutation rejected", flush=True)
        else:
            raise AssertionError(label + " mutation passed")

if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", nargs="?", choices=("all",), default="all")
    modes = parser.add_mutually_exclusive_group()
    for name in ("model", "node", "controls"):
        modes.add_argument("--" + name + "-only", dest="selection", action="store_const", const=name)
    parser.add_argument("--scene", choices=SCENES)
    args = parser.parse_args()
    mode = args.selection or args.mode
    if args.scene and mode != "node":
        parser.error("--scene requires --node-only")
    if mode in ("all", "model"): model()
    if mode in ("all", "node"): nodes(args.scene)
    if mode in ("all", "controls"): controls()
