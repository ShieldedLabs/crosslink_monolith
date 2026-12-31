#!/usr/bin/env python3
"""Reproduce the native v5 arithmetic verifier exit projection. No live Rust edits."""
import argparse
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

# The independently evolving compression and packing bodies in mod.rs are
# outside this projection. Each retained item is unique and byte-pinned.
# Record the full source hash and the exact 1-based ranges in the manifest.
RECORDS = (
    b"pub mod v5;\n",
    b"""struct Instance {
    key: [u64; 4],
    paths: Vec<Path>,
    seed: Digest,
}
""",
    b"""struct Opening<'a, W> {
    transcript: Transcript<'a>,
    shape: StackShape,
    root: Digest,
    target: verifier::E,
    basis: W,
}
""",
)

SOURCES = {
    "lib.rs": (SRC / "mod.rs", None, None),
    "v5.rs": (
        SRC / "v5.rs",
        "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf",
        [(5, 5), (8, 8), (31, 31), (34, 36), (248, 266)],
    ),
    "witness.rs": (
        ENGINE / "upstream/crates/prover/lean_vm_core/src/witness.rs",
        "3fa5d1776a287091df8a4997954294edd816073b26c85c85576399089b2ac788",
        [(17, 20)],
    ),
}
# The native impl Fn argument and return types meet at a single closure
# type. Its mathematical interpretation lives in RustExit.TypesExternal.
PRELUDE = b"""#![allow(dead_code, unused_variables)]
extern crate self as verifier;
extern crate self as compact;
mod witness;
use witness::StackShape;
use typed::{Path, Transcript, reduce_stack, verify_whir, v5_initial_domain, Read, E};
#[derive(Clone,Copy)]
struct Digest(pub [u8;32]);
type Result<T> = core::result::Result<T, Error>;
struct Error;
impl From<typed::VerifierError> for Error {
    fn from(_: typed::VerifierError) -> Self { Error }
}
mod typed {
    use super::{Digest, Instance, Opening};
    pub struct Path;
    pub struct E;
    pub struct Basis;
    pub struct Read;
    pub struct VerifierError;
    pub struct Transcript<'a>(&'a [u8]);
    impl<'a> Transcript<'a> {
        pub fn finish(self) -> Result<Read, VerifierError> { unreachable!() }
    }
    pub fn v5_initial_domain() -> [u8;32] {unreachable!()}
    pub fn reduce_stack<'a>(ctx: &Instance, tail: &'a [u8], iv: Digest, seed: Digest)
        -> super::Result<Opening<'a, Basis>> {unreachable!()}
    pub fn verify_whir(t: &mut Transcript<'_>, log_n: usize, lanes: usize, rate: usize,
        target: E, root: Digest, basis: &Basis) -> Result<(), VerifierError> {unreachable!()}
}
"""
INSERT = {"lib.rs": dict(enumerate(PRELUDE.splitlines(), start=1))}


def project() -> dict:
    files = {}
    for name, (src, pin, ranges) in SOURCES.items():
        data = src.read_bytes()
        lines = data.splitlines(keepends=True)
        full = digest(src)
        if name == "lib.rs":
            ranges = []
            for item in RECORDS:
                header = item.splitlines(keepends=True)[0]
                require(lines.count(header) == 1, f"Ambiguous item in {src}: {header!r}")
                start = lines.index(header)
                stop = start + item.count(b"\n")
                require(b"".join(lines[start:stop]) == item, f"Source drift in {src}: {header!r}")
                ranges.append((start + 1, stop))
        else:
            require(full == pin, f"Unreviewed source: {src}")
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
            "full": full, "retained": ranges, "projection": digest(projected),
        }
    return files


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    files = project()
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", "rust_exit", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    llbc = Path("rust_exit.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustExit" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustExit"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        raw = Path(name).read_bytes()
        model = raw
        if name == "Funs.lean":
            # Expose the opaque callbacks as a local parameter.
            # Check that every generated operation is byte-identical.
            target = b"namespace RustExit\n"
            param = b"variable [Callbacks]\n"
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
    bridges = ("RustExit/TypesExternal.lean", "RustExit/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 read_equations, including exact calls, scalar targets and finish",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustExit/Types.lean", "RustExit/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "exit.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustExit/Types.lean", "RustExit/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Exit projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
