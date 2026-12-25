"""FC-S021 bounded model, node traces, and negative controls."""
import os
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

class IncompleteEvidence(ValueError):
    """The capture does not show the required scenario observations."""


def coverage(rows, name):
    """Require scenario witnesses in addition to checking every recorded root."""
    parents, histories, siblings = {}, {}, {}
    observed, restored = set(), None
    facts = set()
    for line in rows.splitlines():
        f = line.split()
        if not f:
            continue
        if f[0] == "BFT" and int(f[1]) >= 2:
            facts.add("BFT successor")
        elif f[0] == "Restore" and f[1] in observed:
            facts.add("restore of observed branch")
            if int(f[2]) > 0:
                facts.add("nonempty restore")
                restored = f[1]
        elif f[0] == "PoW":
            block, parent, leaf = f[2], f[3], f[9]
            history = histories.get(parent, ())
            if leaf != "-":
                key = (parent, leaf[:80])
                group = siblings.setdefault(key, {})
                if any(other != block and other_leaf != leaf
                       for other, other_leaf in group.items()):
                    facts.add("alternative sibling certificates")
                group[block] = leaf
                if not history or history[-1] != leaf:
                    history += (leaf,)
                heights = [int.from_bytes(bytes.fromhex(item)[32:40], "little")
                           for item in history]
                if heights == [0, 2]:
                    facts.add("PoW skips an uncited TFC")
                if parent in parents:
                    grandparent = parents[parent]
                    if (histories.get(parent) == history
                            and histories.get(grandparent) == history):
                        facts.add("two exact repeats")
            if restored is not None and block not in observed:
                ancestor, visited = parent, set()
                while ancestor not in visited:
                    if ancestor == restored:
                        facts.add("new descendant after restore")
                        break
                    visited.add(ancestor)
                    if ancestor not in parents:
                        break
                    ancestor = parents[ancestor]
            parents[block], histories[block] = parent, history
            observed.add(block)
    required = {
        SCENES[0]: {"alternative sibling certificates", "BFT successor",
                    "nonempty restore", "new descendant after restore"},
        SCENES[1]: {"PoW skips an uncited TFC", "BFT successor",
                    "restore of observed branch"},
        SCENES[2]: {"two exact repeats"},
    }[name]
    missing = required - facts
    if missing:
        raise IncompleteEvidence("incomplete " + name + ": " + ", ".join(sorted(missing)))
    return facts

def nodes(selected_scene=None, *, audit=False):
    for name in (SCENES if selected_scene is None else (selected_scene,)):
        if audit:
            from citations.history_audit import run_audit
            parent = Path(os.environ.get("FORMAL_EVIDENCE_DIR", ROOT / "zebra-crosslink/target"))
            directory = Path(tempfile.mkdtemp(prefix="fc-s021-audit-", dir=parent)) / "audit"
            rows, n = run_audit(name, REGTEST_GENESIS, directory, skip=name == SCENES[1])
        else:
            rows = capture_history(name)
            n = check(rows, genesis=REGTEST_GENESIS)
        coverage(rows, name)
        print(name, n, "accepted or restored observations", flush=True)

def controls():
    rows = capture_history(SCENES[0])
    check(rows, genesis=REGTEST_GENESIS)
    coverage(rows, SCENES[0])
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
    parser.add_argument("--audit", action="store_true", help="audit a selected node scene")
    args = parser.parse_args()
    mode = args.selection or args.mode
    if args.scene and mode != "node":
        parser.error("--scene requires --node-only")
    if args.audit and (mode != "node" or not args.scene):
        parser.error("--audit requires a selected node scene")
    if mode in ("all", "model"): model()
    if mode in ("all", "node"): nodes(args.scene, audit=args.audit)
    if mode in ("all", "controls"): controls()
