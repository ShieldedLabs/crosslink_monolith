#!/usr/bin/env python3
"""Reproduce the native v5 trait adapter projection. No live Rust edits."""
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
        [(720, 744)],
    ),
    "v5.rs": (
        SRC / "v5.rs",
        "60fd3b1352356ad2b169c293a70e5034db857353c2957426f041845ed65fe7bf",
        [(5, 5), (14, 15), (18, 18), (21, 22), (24, 24), (268, 367)],
    ),
    "v5/geometry.rs": (
        SRC / "v5/geometry.rs",
        "b6dab12f3a76b0621bd95d64a7c17f69ad5bc1aa76931336752ad95ccf8209e9",
        [(1, 254)],
    ),
    "v5/intro.rs": (
        SRC / "v5/intro.rs",
        "870ce64f799d0a347c8fd8c5501d3f61b229b761693bd11696718e47f7e72885",
        [(1, 201)],
    ),
    "v5/phase.rs": (
        SRC / "v5/phase.rs",
        "ee3c6211773cf8bf5f30bf69cff06cc1c24c827644e11eac2033652512b79fe2",
        [(1, 198)],
    ),
    "v5/level.rs": (
        SRC / "v5/level.rs",
        "c699edf6e9e331da11c9dea639753fbc53bfbbd664172a41e3315055731f47a8",
        [(1, 75)],
    ),
    "v5/outer.rs": (
        SRC / "v5/outer.rs",
        "970cfb37a5f604485f48a36dd92c564f0d04d2348b61410a81ec9cfc1deda2a2",
        [(1, 145)],
    ),
    "v5/ood.rs": (
        SRC / "v5/ood.rs",
        "7660683819e2c57b956d0ccebd6bd66c95e4542c6d764f38bf6ec843184cbbe1",
        [(1, 25)],
    ),
}
# The leaf calls are supplied from the independently projected transcript
# and controllers. The erased language-level proof lifetime still appears in
# the Rust adapter signatures, via a projection to opaque State. Reader keeps
# its exclusive transcript borrow. Ordinary diagnostic payloads are discarded by the caller.
PRELUDE = b"""#![allow(dead_code, unused_variables)]
extern crate self as verifier;
extern crate self as compact;
extern crate self as anyhow;
mod v5;
pub use typed::{VerifierError, Transcript, Error};
#[derive(Clone, Copy)]
pub struct Digest(pub [u8;32]);
pub type Result<T,E=Error> = core::result::Result<T,E>;
#[macro_export]
macro_rules! anyhow {
    ("position depth") => {crate::typed::other()};
    ("position index") => {crate::typed::other()};
    ("level") => {crate::typed::other()};
}
pub mod typed {
    use super::Digest;
    pub struct Error;
    pub struct VerifierError;
    pub struct E { pub c0: u64, pub c1: u64, pub c2: u64 }
    pub struct K(pub u64);
    pub struct State;
    pub trait Carrier { type State; }
    impl<'a> Carrier for &'a () { type State = State; }
    pub type Transcript<'a> = <&'a () as Carrier>::State;
    pub fn other() -> Error { unreachable!() }
    impl From<VerifierError> for Error {
        fn from(x: VerifierError) -> Self { unreachable!() }
    }
    impl State {
        pub fn sample(&mut self) -> E { unreachable!() }
        pub fn next_digest(&mut self) -> Result<Digest, VerifierError> { unreachable!() }
        pub fn next_scalar(&mut self) -> Result<E, VerifierError> { unreachable!() }
        pub fn next_scalars(&mut self, count: usize) -> Result<Vec<E>, VerifierError> { unreachable!() }
        pub fn grind_check(&mut self, bits: u32) -> Result<(), VerifierError> { unreachable!() }
        pub fn merkle(&mut self, root: Digest, height: usize, queries: &[u64],
                      row_words: usize, leaf_words: usize) -> Result<Vec<Vec<K>>, VerifierError> {
            unreachable!()
        }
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


# Aeneas emits a final restoration function on all three concrete methods
# of Reader(&mut Transcript). Its generic trait declaration omits that
# result. Specialize those three return types to the concrete projection.
# No generated executable definition is rewritten. The identity of each
# generated restoration is a proved statement in NativeAdapters.
BEFORE = """structure OodReader (Self : Type _) (Self_Error : Type _) where
  root : Self → Result ((core.result.Result (Array Std.U8 32#usize)
    Self_Error) × Self)
  draw : Self → Result Self
  value : Self → Result ((core.result.Result Unit Self_Error) × Self)"""
AFTER = """structure OodReader (Self : Type _) (Self_Error : Type _) where
  root : Self → Result ((core.result.Result (Array Std.U8 32#usize)
    Self_Error) × Self × (Self → Self))
  draw : Self → Result (Self × (Self → Self))
  value : Self → Result ((core.result.Result Unit Self_Error) × Self × (Self → Self))"""


def specialize(name: str, raw: str) -> str:
    # Keep the enum distinct from RustGeometry.PositionError. The Lean
    # discriminant macro generates a global instance using the bare name.
    a, b = ".PositionError", ".AdapterPositionError"
    require(a in raw and b not in raw and AFTER not in raw, "Unexpected projection")
    expected = 1 if name == "Types.lean" else 0
    require(raw.count(BEFORE) == expected, "Unexpected OodReader declaration")
    text = raw.replace(a, b).replace(BEFORE, AFTER)
    require(text.replace(AFTER, BEFORE).replace(b, a) == raw, "Irreversible projection")
    return text


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    files = project()
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", "rust_adapters", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::v5", "--opaque", "crate::typed"]
    for name in ("read_ood", "v5::intro", "v5::geometry", "v5::phase", "v5::level", "v5::outer"):
        charon += ["--opaque", "crate::" + name]
    charon += ["--include", "crate::v5::geometry::PositionError"]
    charon += ["--include", "crate::typed::E"]
    llbc = Path("rust_adapters.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustAdapters" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustAdapters"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_text(specialize(name, Path(name).read_text()))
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
    bridges = ("RustAdapters/TypesExternal.lean", "RustAdapters/FunsExternal.lean")
    evidence = {
        "scope": "Pinned v5 first-pass adapters with explicit imported methods",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustAdapters/Types.lean", "RustAdapters/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "adapters.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustAdapters/Types.lean", "RustAdapters/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Adapter projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
