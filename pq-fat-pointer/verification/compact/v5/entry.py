#!/usr/bin/env python3
"""Reproduce the native v5 public verifier projection. No live Rust edits."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
ENGINE = HERE.parents[2] / "engine"
SRC = ENGINE / "src/flat"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# Inclusive 1-based ranges, keeping original line numbers and bytes.
# Any change to a source file requires a separate review, even outside these ranges.

V5 = SRC / "v5.rs"
COMPACT = ENGINE / "compact" / "src" / "lib.rs"
V5_PIN = "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf"
COMPACT_PIN = "cc3f3773ddf0b4f572c9a6a19d8348014558f4d3dc227690dff0fe3311a31578"
RANGES = [(5, 6), (32, 32), (177, 180), (198, 202), (232, 234)]
TRAIT = [(236, 239), (241, 243), (245, 246)]

PRELUDE = b"""#![allow(dead_code,unused_variables,unused_imports)]
pub mod v5;
pub mod typed {
use compact::Kernel;
use super::v5::Native;
pub struct Tape;
"""


# Import the exact Native impl signatures. The two omitted bodies are pinned
# to the other projection and supplied by its completed translation in Lean.
def check_links() -> dict:
    engine = tomllib.loads((ENGINE / "Cargo.toml").read_text())
    library = tomllib.loads((ENGINE / "compact" / "Cargo.toml").read_text())
    dep = engine["dependencies"]["compact"]
    require(dep == {"package": "crosslink-compact", "path": "compact"} and
            library["package"]["name"] == dep["package"] and
            library["lib"]["name"] == "rust_roster" and
            engine["package"]["edition"] == library["package"]["edition"] == "2024",
            "Review compact dependency or edition")
    source = json.loads((HERE / "equations.json").read_text())["translation"]["inputs"]
    native = source["v5.rs"]
    covered = {n for i, j in native["retained"] for n in range(i, j+1)}
    require(native["full"] == V5_PIN and source["lib.rs"]["full"] == COMPACT_PIN and
            set(range(232,247)) <= covered, "Review Native method import")
    return dep


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    source = V5.read_bytes()
    lines = source.splitlines(keepends=True)
    compact = COMPACT.read_bytes()
    require(hashlib.sha256(source).hexdigest() == V5_PIN and
            hashlib.sha256(compact).hexdigest() == COMPACT_PIN, "Unreviewed entry source")
    keep = {i for a, b in RANGES for i in range(a, b + 1)}
    require(1 <= min(keep) <= max(keep) <= len(lines), "Invalid entry span")
    trait = {i for a, b in TRAIT for i in range(a, b + 1)}
    require(trait == set(range(236, 247)) - {240, 244} and max(trait) <= len(lines),
            "Unexpected Kernel method bodies")
    Path("lib.rs").write_bytes(PRELUDE + b"".join(
        lines[i-1] if i in trait else b"        unreachable!()\n" for i in range(236, 247)) + b"}\n")
    Path("v5.rs").write_bytes(b"".join(
        row if i in keep else b"\n" for i, row in enumerate(lines[:max(keep)], start=1)))
    Path("compact.rs").write_bytes(compact)
    flags = profile["flags"]
    require(profile["crate"]["lib"] == "rust_roster" and
            profile["crate"]["edition"] == "2024", "Review extraction profile")
    common = ["--crate-type", "lib", "--edition", "2024",
              "--target", profile["target"]["triple"], *flags["rustc"]]
    dep = [*common, "--crate-name", "rust_roster", "compact.rs"]
    require(output("rustc", *dep, "--emit=dep-info=-") == "compact.rs:",
            "Unexpected compact dependency list")
    # Rust metadata records the working directory. Normalize that single
    # local path so even the intermediate archive is reproducible.
    run("rustc", *dep, "--remap-path-prefix", f"{path}=.", "-o", "librust_roster.rlib")
    rust = [*common, "--crate-name", "rust_entry",
            "--extern", "compact=librust_roster.rlib", "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == ["lib.rs:", "v5.rs:"], f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    llbc = Path("rust_entry.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustEntry" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    dest = work / "RustEntry"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        raw = Path(name).read_bytes()
        model = raw
        if name == "Funs.lean":
            target = b"namespace RustEntry\n"
            param = b"variable [RustEquations.SecondPass]\n"
            require(raw.count(target) == 1 and param not in raw, "Unexpected namespace")
            model = raw.replace(target, target + param)
            require(model.replace(param, b"") == raw, "Non-reversible parameter binding")
        (dest / name).write_bytes(model)
    return {"v5": V5_PIN, "retained": RANGES, "compact": COMPACT_PIN, "trait": TRAIT,
            "prelude": digest("lib.rs"), "projection": digest("v5.rs"),
            "dependency": dep + ["--remap-path-prefix", "<projection>=."],
            "archive": digest("librust_roster.rlib"), "rust": rust, "charon": charon, "aeneas": lean,
            "llbc": digest(llbc), "raw": generated}


def check(work: Path, emit: bool) -> None:
    require(work.is_absolute(), "Specify a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    bridges = ("RustEntry/TypesExternal.lean", "RustEntry/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 public verifiers with explicit imported methods",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "link": check_links(),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustEntry/Types.lean", "RustEntry/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "entry.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustEntry/Types.lean", "RustEntry/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Entry projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
