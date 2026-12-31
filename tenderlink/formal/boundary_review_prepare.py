#!/usr/bin/env python3
"""Independent, offline extraction/pin checks; writes only a NEW review workspace.

Run from repository root with the arithmetic and retention worktree paths.
The workspace mirrors only explicitly listed inputs so the unchanged extraction
unit tests cannot create scratch files in an author's checkout.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

FORMAL = Path(__file__).resolve().parent
ROOT = FORMAL.parent.parent
ARITH_FILES = [
    "tenderlink/formal/machine_arithmetic.py",
    "tenderlink/formal/machine_arithmetic_test.py",
    "tenderlink/formal/machine_arithmetic_harness.rs",
    "tenderlink/formal/machine_arithmetic_guards.rs",
    "tenderlink/src/engine.rs",
    "tenderlink/src/engine/core.rs",
    "tenderlink/src/engine/chain.rs",
    "librustzcash/zcash_primitives/src/bft.rs",
]
LEAN_FILES = ["retention_unbounded_pool.lean", "retention_unbounded_callbacks.lean"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("arithmetic", type=Path)
    p.add_argument("retention", type=Path)
    p.add_argument("--work", type=Path, default=ROOT / ".boundary-review-work")
    args = p.parse_args()
    arith, retention, work = (x.resolve() for x in (args.arithmetic, args.retention, args.work))
    if not work.is_relative_to(ROOT) or work.exists():
        p.error("--work must be new and inside this review worktree")
    for relative in ARITH_FILES:
        dst = work / relative
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(arith / relative, dst)
        assert digest(arith / relative) == digest(dst)
    local_formal = work / "tenderlink/formal"
    out = local_formal / "results"
    out.mkdir()
    lean_dir = work / "lean"
    lean_dir.mkdir()
    for name in LEAN_FILES:
        shutil.copyfile(retention / "tenderlink/formal" / name, lean_dir / name)
        assert digest(retention / "tenderlink/formal" / name) == digest(lean_dir / name)

    pins = {}
    for base, paths in [
        (arith, ARITH_FILES + [
            "tenderlink/formal/MACHINE_ARITHMETIC.md",
            "tenderlink/formal/results/machine-arithmetic-generated.rs",
            "tenderlink/formal/results/machine-arithmetic-extraction.json",
            "tenderlink/formal/results/machine-arithmetic-proofs.log",
            "tenderlink/formal/results/machine-arithmetic-tool-provenance.json",
        ]),
        (retention, ["tenderlink/formal/" + x for x in LEAN_FILES] + [
            "tenderlink/formal/RETENTION.md",
            "tenderlink/formal/results/retention-unbounded-pool.log",
            "tenderlink/formal/results/retention-unbounded-callbacks.log",
        ]),
    ]:
        for relative in paths:
            path = base / relative
            pins[str(path)] = digest(path)
            print(f"INPUT {digest(path)}  {path}", flush=True)
        commit = subprocess.check_output(["git", "-C", str(base), "rev-parse", "HEAD"], text=True).strip()
        print(f"COMMIT {base} {commit}", flush=True)
    (work / "input-pins.json").write_text(json.dumps(pins, indent=2) + "\n")

    command = [sys.executable, str(local_formal / "machine_arithmetic_test.py")]
    print("COMMAND " + " ".join(command), flush=True)
    subprocess.run(command, check=True)
    command = [sys.executable, str(local_formal / "machine_arithmetic.py")]
    print("COMMAND " + " ".join(command), flush=True)
    subprocess.run(command, check=True)
    for name in ["machine-arithmetic-generated.rs", "machine-arithmetic-extraction.json"]:
        assert (out / name).read_bytes() == (arith / "tenderlink/formal/results" / name).read_bytes(), name
        print(f"EXACT_REGEN_PASS {name} {digest(out / name)}", flush=True)

    # Deliberately independent of the author's brace scanner: exact, reviewed
    # source line ranges, including the complete PV and PC branch boundaries.
    generated = (out / "machine-arithmetic-generated.rs").read_text()
    ranges = {
        "tenderlink/src/engine.rs": [(60, 68), (116, 144), (195, 204), (223, 228), (421, 461)],
        "tenderlink/src/engine/core.rs": [(9, 48), (644, 662), (672, 716)],
        "tenderlink/src/engine/chain.rs": [(15, 15), (17, 35)],
        "librustzcash/zcash_primitives/src/bft.rs": [(1372, 1384), (1386, 1402)],
    }
    # Adjacent source items are separately inserted. Check each independently;
    # remove only the indentation before its first source token, as take() does.
    ranges["tenderlink/src/engine.rs"] = [(60, 68), (116, 144), (195, 201), (202, 204),
        (223, 225), (226, 228), (421, 427), (429, 432), (433, 456), (458, 461)]
    for relative, spans in ranges.items():
        lines = (work / relative).read_text().splitlines()
        for first, last in spans:
            exact = "\n".join(lines[first - 1:last]).lstrip()
            assert generated.count(exact) == 1, (relative, first, last)
            print(f"INDEPENDENT_EXACT_SLICE_PASS {relative}:{first}-{last}", flush=True)
    for relative in ARITH_FILES:
        assert digest(arith / relative) == digest(work / relative), relative
    print("PREPARE_AND_EXTRACTION_PASS", flush=True)


if __name__ == "__main__":
    main()
