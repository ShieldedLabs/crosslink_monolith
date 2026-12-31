#!/usr/bin/env python3
"""Reproduce the native v5 first-pass caller projection. No live Rust edits."""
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
        [(177, 180), (182, 182)],
    ),
    "v5.rs": (
        SRC / "v5.rs",
        "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf",
        [(5, 6), (8, 8), (10, 10), (31, 31), (34, 36), (205, 211),
         (215, 217), (230, 241), (246, 246), (369, 378)],
    ),
    "v5/binding.rs": (
        SRC / "v5/binding.rs",
        "0c2d94b2dc29c2eba57e9377cc70c80db2606f9b67ee5159a9fcc67cee0a94c3",
        [(5, 6), (10, 10), (14, 30)],
    ),
}
# Stub signatures stand for independently translated methods. Charon
# treats their module as opaque and the Lean adapter supplies their bodies.
PRELUDE = b"""#![allow(dead_code, unused_variables)]
extern crate self as verifier;
extern crate self as compact;
extern crate self as anyhow;
mod v5;
pub use typed::{Read, VerifierError, Transcript, geometry, intro, ood, outer,
               whir_queries, v5_initial_domain};
pub struct Digest(pub [u8;32]);
pub enum CallerError { Signers, Shape, Verification(VerifierError), Other }
pub type Result<T> = core::result::Result<T, CallerError>;
impl From<VerifierError> for CallerError {
    fn from(x: VerifierError) -> Self { CallerError::Verification(x) }
}
#[macro_export]
macro_rules! anyhow {
    ("signers") => {crate::CallerError::Signers};
    ("shape") => {crate::CallerError::Shape};
}
pub mod typed {
    use super::Digest;
    pub struct Read;
    impl PartialEq for Read { fn eq(&self, _: &Self) -> bool { unreachable!() } }
    pub struct VerifierError;
    pub struct Transcript<'a>(&'a [u8]);
    impl<'a> Transcript<'a> {
        pub fn new(p: &'a [u8], iv: Digest, seed: Digest, checked: bool) -> Self { unreachable!() }
        pub fn finish(self) -> Result<Read, VerifierError> { unreachable!() }
    }
    pub fn v5_initial_domain() -> [u8;32] { unreachable!() }
    pub fn whir_queries(mu: usize, rate: usize) -> Option<&'static [usize]> { unreachable!() }
    pub mod geometry {
        pub fn shape(n: usize) -> Option<(usize,usize,usize,usize,usize,usize)> { unreachable!() }
    }
    pub mod ood {
        use super::*;
        pub fn read(t: &mut Transcript<'_>, count: usize) -> Result<Digest, VerifierError> { unreachable!() }
    }
    pub mod intro {
        use super::*;
        pub fn run(t: &mut Transcript<'_>, log: usize, high: usize, groups: usize)
            -> Result<(), VerifierError> { unreachable!() }
    }
    pub mod outer {
        use super::*;
        pub fn run(t: &mut Transcript<'_>, root: Digest, mu: usize, lanes: usize, counts: &[usize])
            -> crate::Result<Digest> { unreachable!() }
    }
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
    rust = ["--crate-type", "lib", "--crate-name", "rust_walk", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    llbc = Path("rust_walk.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustWalk" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustWalk"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_bytes(Path(name).read_bytes())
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
    bridges = ("RustWalk/TypesExternal.lean", "RustWalk/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 first-pass callers with explicit imported methods",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustWalk/Types.lean", "RustWalk/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "walk.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustWalk/Types.lean", "RustWalk/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Caller projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
