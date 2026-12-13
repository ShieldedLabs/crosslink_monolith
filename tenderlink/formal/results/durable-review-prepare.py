#!/usr/bin/env python3
"""Offline independent review setup: immutable git inputs, new private workspace.

Run from this worktree root. No author olean/build output is imported. The
unchanged extraction driver runs only in the new source mirror. Everything
written stays under the worktree's results/durable-review-work directory.
"""
import hashlib
import json
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[3]
OUT = ROOT / "tenderlink/formal/results"
WORK = OUT / "durable-review-work"
DURABLE = "931602e32da9e4738a47bbf8e5b6e8c50c4f62d2"
SIGNING = "8e1e0f584ec7e2368f1087977e8b3b3566e5acf9"
SOURCES = {
    DURABLE: ["tenderlink/formal/durability_unbounded.lean", "tenderlink/formal/DURABILITY_UNBOUNDED.md"],
    SIGNING: ["tenderlink/src/d28.rs", "tenderlink/formal/signing_order.py",
              "tenderlink/formal/signing_order.rs.in", "tenderlink/formal/SIGNING_ORDER.md",
              "tenderlink/formal/results/signing-order-generated.rs",
              "tenderlink/formal/results/signing-order-extraction.json",
              "tenderlink/formal/results/machine-arithmetic-tool-provenance.json"],
}
AUTHOR = {
    DURABLE: Path("/var/tmp/d28-durability2-20261129"),
    SIGNING: Path("/var/tmp/d28-rust-arithmetic-20261129"),
}

def sha(data):
    return hashlib.sha256(data).hexdigest()

def git_bytes(commit, path):
    return subprocess.check_output(["git", "show", f"{commit}:{path}"], cwd=ROOT)

def main():
    WORK.mkdir()  # refuse reuse of a previous build
    pins = []
    for commit, names in SOURCES.items():
        for name in names:
            data = git_bytes(commit, name)
            assert (AUTHOR[commit] / name).read_bytes() == data, ("author differs", name)
            pins.append({"commit": commit, "path": name, "sha256": sha(data)})
            print(f"INPUT {commit} {sha(data)} {name}", flush=True)
            if name.endswith("durability_unbounded.lean"):
                dest = WORK / "lean/durability_unbounded.lean"
                assert sha(data) == "7075ce78d5e68b8246c269c456d382785334131953f4855790b2694b4170dd19"
            elif name in SOURCES[SIGNING][:3]:
                dest = WORK / name
            else:
                continue
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
    source = WORK / "tenderlink/src/d28.rs"
    assert source.read_bytes() == (ROOT / "tenderlink/src/d28.rs").read_bytes()
    print("REVIEW_WORKTREE_SOURCE_IDENTICAL", flush=True)
    formal = WORK / "tenderlink/formal"
    for args in [["--self-test"], []]:
        command = [sys.executable, str(formal / "signing_order.py"), *args]
        print("COMMAND " + " ".join(command), flush=True)
        subprocess.run(command, check=True)
    for name in ["signing-order-generated.rs", "signing-order-extraction.json"]:
        generated = (formal / "results" / name).read_bytes()
        assert generated == git_bytes(SIGNING, "tenderlink/formal/results/" + name), name
        print(f"BYTE_IDENTICAL_REGEN {sha(generated)} {name}", flush=True)

    # Independent of the author's brace scanner and emitted ranges: full reviewed
    # source items copied from explicit first/last line numbers.
    ranges = [(82,90), (235,239), (240,244), (246,252), (505,511),
              (975,983), (986,992), (995,1001), (1002,1004), (1008,1013),
              (1144,1147), (1148,1150), (1173,1203), (1204,1243)]
    text = (formal / "results/signing-order-generated.rs").read_text()
    lines = source.read_text().splitlines()
    for first, last in ranges:
        exact = "\n".join(lines[first-1:last]).lstrip()
        assert text.count(exact) == 1, (first, last)
        print(f"INDEPENDENT_EXACT_SLICE_PASS tenderlink/src/d28.rs:{first}-{last} {sha(exact.encode())}", flush=True)
    (OUT / "durable-review-input-pins.json").write_text(json.dumps(pins, indent=2) + "\n")
    print("PREPARE_AND_EXTRACTION_PASS", flush=True)

if __name__ == "__main__":
    main()
