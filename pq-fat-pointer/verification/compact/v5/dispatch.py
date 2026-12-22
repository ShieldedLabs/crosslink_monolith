#!/usr/bin/env python3
"""Reproduce the checked standalone WHIR dispatch projection. No live Rust edits."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
ENGINE = HERE.parents[2] / "engine"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

VERIFIER = ENGINE / "upstream/crates/verifier/src"
SOURCES = {
    "whir.rs": (
        VERIFIER / "whir.rs",
        "9a2a1e068ae560c7e8a02f6f2f998caabeaee0fc2e865edc25487f4599deb90e",
        [(15, 15), (43, 47), (258, 262), (271, 291), (322, 363)],
    ),
    "whir/checked_host.rs": (
        VERIFIER / "whir/checked_host.rs",
        "a3655ecb3507f96db1507c80a6bd6ae92a4e52798346d807fb53890d4e4bfb01",
        [(15, 20)],
    ),
}
# The walker and Host borrow the same typed oracle. Aeneas cannot yet
# translate the dynamically sized Rust trait type. No call is erased.
BASIS = {"whir.rs": [278, 330], "whir/checked_host.rs": [17]}
CALLABLE = b"dyn Fn(&[E]) -> E"
CHECKED = VERIFIER / "whir/checked.rs"
CHECKED_PIN = "f6abbf51af963ad309da043181be50c0ff55d94b459d2f15d4c9a8e8b615e548"
PRELUDE = b"""#![allow(dead_code, unused_variables, unused_mut, non_upper_case_globals)]
pub mod whir;
pub mod typed {
    use super::whir::WhirConfig;
    pub struct E;
    pub struct Digest;
    pub struct Basis;
    pub struct WhirRequest;
    pub struct GluedClaim;
    pub struct VerifierError;
    impl VerifierError { pub const WhirShape: Self = Self; }
    pub struct Transcript<'a>(&'a [u8]);
    impl Transcript<'_> { pub fn checked(&self) -> bool {unreachable!()} }
    pub fn require(good: bool, e: VerifierError) -> Result<(), VerifierError> {unreachable!()}
    pub fn derive_config(n: usize, rate: usize) -> Result<WhirConfig, VerifierError> {unreachable!()}
}
"""
INSERT = {
    "whir.rs": {
        1: b"use crate::typed::*;",
        2: b"mod checked_host;",
        3: b"mod checked {",
        4: b"    use super::{checked_host::Host, *};",
        5: b"    pub fn run(r: &mut Host<'_, '_>, log_n: usize, lanes: usize, mut claim: E, mut root: Digest,",
        6: b"      folds: &[usize], rates: &[usize], counts: &[usize]) -> Result<(), VerifierError> {unreachable!()}",
        7: b"}",
        364: b"    unreachable!()",
        365: b"}",
    },
    "whir/checked_host.rs": {1: b"use crate::typed::*;"},
}


def check_signature() -> None:
    """Verify the opaque run declaration against the checked source extraction."""
    require(digest(CHECKED) == CHECKED_PIN, "Unreviewed checked controller")
    lines = CHECKED.read_bytes().splitlines(keepends=True)
    signature = b"".join(lines[161:171])
    replacements = (
        (b"pub(super) fn run<R: Reader>", b"pub fn run"),
        (b"&mut R", b"&mut Host<'_, '_>"),
        (b"R::Scalar", b"E"),
        (b"R::Root", b"Digest"),
        (b"R::Error", b"VerifierError"),
        (b"counts: &[usize],", b"counts: &[usize]"),
    )
    for src, dst in replacements:
        require(signature.count(src) == 1, f"Unexpected controller type: {src!r}")
        signature = signature.replace(src, dst)
    bridge = INSERT["whir.rs"][5] + INSERT["whir.rs"][6]
    require(b"".join((signature + b"unreachable!()}").split()) == b"".join(bridge.split()),
            "Wrong checked controller declaration")


def project() -> dict:
    check_signature()
    Path("whir").mkdir()
    Path("lib.rs").write_bytes(PRELUDE)
    files = {"lib.rs": {"projection": digest("lib.rs")}}
    for name, (src, pin, ranges) in SOURCES.items():
        data = src.read_bytes()
        lines = data.splitlines(keepends=True)
        full = digest(src)
        require(full == pin, f"Unreviewed source: {src}")
        keep = {i for start, end in ranges for i in range(start, end + 1)}
        insert = INSERT.get(name, {})
        require(keep.isdisjoint(insert), f"Projection overwrite: {name}")
        last = max(keep.union(insert))
        require(1 <= min(keep.union(insert)) <= last <= len(lines), f"Invalid range: {name}")
        changed = [i for i in sorted(keep) if CALLABLE in lines[i - 1]]
        require(changed == BASIS[name], f"Unexpected callable annotation: {name}")
        for i in changed:
            raw = lines[i - 1]
            require(raw.count(CALLABLE) == 1 and b"Basis" not in raw, "Ambiguous callable")
            lines[i - 1] = raw.replace(CALLABLE, b"Basis")
            require(lines[i - 1].replace(b"Basis", CALLABLE) == raw, "Non-reversible specialization")
        projected = Path(name)
        projected.write_bytes(b"".join(
            raw if i in keep else insert.get(i, b"") + b"\n"
            for i, raw in enumerate(lines[:last], start=1)))
        files[name] = {
            "path": src.relative_to(ENGINE).as_posix(),
            "full": full, "retained": ranges, "basis_annotations": changed,
            "projection": digest(projected),
        }
    return files


def translate(work: Path, profile: dict) -> dict:
    path = work / "projection"
    path.mkdir()
    os.chdir(path)
    files = project()
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", "rust_dispatch", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in files),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::whir::verify_whir",
              "--opaque", "crate::typed", "--opaque", "crate::whir::checked"]
    llbc = Path("rust_dispatch.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustDispatch" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.append("-split-files")
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustDispatch"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_bytes(Path(name).read_bytes())
        require(digest(dest / name) == generated[name], "Changed Aeneas translation")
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
    bridges = ("RustDispatch/TypesExternal.lean", "RustDispatch/FunsExternal.lean")
    evidence = {
        "scope": "Pinned standalone WHIR entry and checked branch",
        "run_declaration": {"source": CHECKED.relative_to(ENGINE).as_posix(),
                            "full": CHECKED_PIN, "specialized": [162, 171]},
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustDispatch/Types.lean", "RustDispatch/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "dispatch.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustDispatch/Types.lean", "RustDispatch/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Dispatch projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
