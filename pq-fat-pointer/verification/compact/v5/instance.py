#!/usr/bin/env python3
"""Reproduce the native v5 instance constructor projection. No live Rust edits."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
ROOT = HERE.parents[2]

sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# Inclusive 1-based ranges, keeping original line numbers and bytes.
# Any change to a source file requires a separate review, even outside these ranges.

SOURCES = {
    "lib.rs": (
        ROOT / "engine/src/flat/mod.rs",
        "f1a0d761c70b0ab3a5a77715db57c800583918414f8da905d836cd503b26dd20",
        [(33, 33), (71, 71), (76, 78), (90, 94)],
    ),
    "v5.rs": (
        ROOT / "engine/src/flat/v5.rs",
        "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf",
        [(5, 5), (7, 7), (10, 11), (23, 23), (38, 55), (57, 83), (208, 210), (212, 213), (219, 225), (230, 230)],
    ),
    "v5/decode.rs": (
        ROOT / "engine/src/flat/v5/decode.rs",
        "95e8bbacf29908ee0cfd44a0eaf9ab3a1cd84236adcc81082dfbbfabc5d94862",
        [(1, 81)],
    ),
    "v5/paths.rs": (
        ROOT / "engine/src/flat/v5/paths.rs",
        "ae1452bb2ebcf8989119cd5ab71d726ba94d6e78afcfde8e79f4790e215eaeda",
        [(1, 235)],
    ),
    "v5/binding.rs": (
        ROOT / "engine/src/flat/v5/binding.rs",
        "0c2d94b2dc29c2eba57e9377cc70c80db2606f9b67ee5159a9fcc67cee0a94c3",
        [(5, 5), (7, 8), (11, 12), (14, 14)],
    ),
    "statement.rs": (
        ROOT / "statement/src/lib.rs",
        "1b0681b4418cb36f1290aa8e2a75c8abd934fb6f1341bbaa01bd44fd45cee4db",
        [(9, 13), (16, 22), (25, 29), (32, 35), (100, 119), (124, 124), (126, 145)],
    ),
    "compact.rs": (
        ROOT / "statement/src/compact.rs",
        "b968533a990283b489d20cfcbabe3298dc7e857d8c90214d7f9f4d07c5a810f4",
        [(10, 12), (65, 83)],
    ),
}
# The compile-only Rust prelude supplies opaque operation signatures whose
# Lean imports bind to the separately translated compact and hash models.
PRELUDE = b"""#![allow(dead_code,unused_variables,non_upper_case_globals)]
#![feature(unboxed_closures,fn_traits)]
extern crate self as pq_statement;
extern crate self as anyhow;
mod statement;
pub mod compact;
pub use statement::{Context,Vote,Statement};
pub use typed::Error;
use v5::paths::Path;
pub struct Digest(pub [u8;32]);
pub type Result<T> = core::result::Result<T,Error>;
#[macro_export]
macro_rules! anyhow {
    ("oversized statement hash input") => {crate::typed::Error::msg("oversized statement hash input")};
}
pub mod typed {
    pub struct Error;
    pub struct Message;
    impl Error {pub const msg: Message=Message;}
    impl<'a> FnOnce<(&'a str,)> for Message {type Output=Error; extern "rust-call" fn call_once(self,_:(&'a str,))->Error {Error}}
    pub fn statement_hash(st: &[u8],rows: &[u8],hints: &[u8]) -> Option<[u8;32]> {unreachable!()}
    pub mod blake3 {
        pub struct Hasher;
        pub struct Hash;
        impl Hasher {
            pub fn new_derive_key(context: &str) -> Self {unreachable!()}
            pub fn update(&mut self,part: &[u8]) -> &mut Self {unreachable!()}
            pub fn finalize(&self) -> Hash {unreachable!()}
        }
        impl Hash { pub fn as_bytes(&self) -> &[u8;32] {unreachable!()} }
    }
}
"""
INSERT = {
    "lib.rs": dict(enumerate(PRELUDE.splitlines(), start=1)),
    "compact.rs": {5: b"use super::Statement;", 6: b"pub use crate::typed::statement_hash;"},
    "statement.rs": {5: b"use crate::typed::blake3;"},
}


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
            "path": src.relative_to(ROOT).as_posix(),
            "full": pin, "retained": ranges, "projection": digest(projected),
        }
    return files


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    files = project()
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", "rust_instance", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    for name in ("statement", "compact", "words"):
        charon += ["--start-from", "crate::" + name]
    for name in ("statement::derive", "v5::decode", "v5::paths"):
        charon += ["--opaque", "crate::" + name]
    for name in ("v5::decode::Fields", "v5::paths::Error", "typed::Error", "typed::Message"):
        charon += ["--include", "crate::" + name]
    llbc = Path("rust_instance.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustInstance" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustInstance"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        # Aeneas emits a discriminant macro which collides with the existing
        # RustPaths.Error. Qualify this one local enum with a reversible rename.
        raw = Path(name).read_bytes()
        before, after = b"v5.paths.Error", b"v5.paths.InputPathError"
        require(before in raw and after not in raw, "Unexpected paths enum")
        data = raw.replace(before, after)
        require(data.replace(after, before) == raw, "Non-reversible model rename")
        (dest / name).write_bytes(data)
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
    bridges = ("RustInstance/TypesExternal.lean", "RustInstance/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 instance constructor with explicit imported methods",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustInstance/Types.lean", "RustInstance/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "instance.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustInstance/Types.lean", "RustInstance/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Instance projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
