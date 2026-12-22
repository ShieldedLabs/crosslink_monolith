#!/usr/bin/env python3
"""Reproduce the native v5 two-pass equations caller projection. No live Rust edits."""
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

SOURCES = {
    "lib.rs": (
        ENGINE / "compact/src/lib.rs",
        "cc3f3773ddf0b4f572c9a6a19d8348014558f4d3dc227690dff0fe3311a31578",
        [(177, 182)],
    ),
    "v5.rs": (
        SRC / "v5.rs",
        "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf",
        [(5, 6), (8, 8), (10, 10), (205, 246)],
    ),
    "v5/binding.rs": (
        SRC / "v5/binding.rs",
        "0c2d94b2dc29c2eba57e9377cc70c80db2606f9b67ee5159a9fcc67cee0a94c3",
        [(5, 44)],
    ),
}
# Stub signatures stand for independently translated methods. Charon
# treats their module as opaque and the Lean adapter supplies their bodies.
PRELUDE = b"""#![allow(dead_code, unused_variables)]
extern crate self as verifier;
extern crate self as compact;
mod v5;
pub use typed::{Read, Statement, Instance, decode_statement, instance, walk, read_equations};
pub struct Digest(pub [u8;32]);
pub mod typed {
    use super::Digest;
    pub struct Read;
    impl PartialEq for Read { fn eq(&self, _: &Self) -> bool { unreachable!() } }
    pub struct Instance;
    pub struct Statement;
    pub struct Error;
    pub struct WalkError;
    pub fn decode_statement(raw: &[u8]) -> Option<Statement> {unreachable!()}
    pub fn instance(st: &Statement, rows: &[u8], hints: &[u8]) -> Result<Instance, Error> {unreachable!()}
    pub fn walk(n: usize, seed: Digest, tail: &[u8]) -> Result<Read, WalkError> {unreachable!()}
    pub fn read_equations(ctx: &Instance, tail: &[u8]) -> Result<Read, Error> {unreachable!()}
}
"""
INSERT = {"lib.rs": dict(enumerate(PRELUDE.splitlines(), start=1))}


def project() -> dict:
    files = {}
    Path("v5").mkdir()
    for name, (src, pin, ranges) in SOURCES.items():
        data = src.read_bytes()
        require(hashlib.sha256(data).hexdigest() == pin, f"Unreviewed source: {src}")
        lines = data.splitlines(keepends=True)
        keep = {i for start, end in ranges for i in range(start, end + 1)}
        insert = INSERT.get(name, {})
        require(keep.isdisjoint(insert), f"Projection overwrite: {name}")
        require(1 <= min(keep) <= max(keep) <= len(lines) and
                all(1 <= i <= max(keep) for i in insert), f"Invalid range: {name}")
        projected = Path(name)
        projected.write_bytes(b"".join(
            raw if i in keep else insert.get(i, b"") + b"\n"
            for i, raw in enumerate(lines[:max(keep)], start=1)))
        files[name] = {
            "path": src.relative_to(ENGINE).as_posix(),
            "full": pin, "retained": ranges, "projection": digest(projected),
        }
    return files


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    files = project()
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", "rust_equations", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    llbc = Path("rust_equations.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustEquations" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustEquations"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        raw = Path(name).read_bytes()
        model = raw
        if name == "Funs.lean":
            # Expose the single remaining opaque callback as a local parameter.
            # Check that every generated operation is byte-identical.
            target = b"namespace RustEquations\n"
            param = b"variable [SecondPass]\n"
            require(raw.count(target) == 1 and param not in raw, "Unexpected namespace")
            model = raw.replace(target, target + param)
            require(model.replace(param, b"") == raw, "Non-reversible parameter binding")
        (dest / name).write_bytes(model)
    return {"inputs": files, "rust": rust, "charon": charon, "aeneas": lean,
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
    bridges = ("RustEquations/TypesExternal.lean", "RustEquations/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 two-pass equations callers with explicit imported methods",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustEquations/Types.lean", "RustEquations/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "equations.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustEquations/Types.lean", "RustEquations/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Equations projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
