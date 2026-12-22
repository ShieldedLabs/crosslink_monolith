#!/usr/bin/env python3
"""Reproduce the native v5 transcript callback projection. No live Rust edits."""
import argparse
import hashlib
import json
import re
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
ENGINE = HERE.parents[2] / "engine"
SRC = ENGINE / "upstream/crates/verifier/src"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# Inclusive 1-based ranges, keeping original line numbers and bytes.
# Any change to a source file requires a separate review, even outside these ranges.
SOURCES = {
    "lib.rs": (
        SRC / "lib.rs",
        "afb0b89ef6f36c3a683048caaa6b83a18581d94f35fb26f6b8b47d47311c778f",
        [(8, 8), (13, 14), (17, 17), (20, 20), (57, 87), (125, 127)],
    ),
    "field.rs": (
        SRC / "field.rs",
        "bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6",
        [(75, 80), (112, 112), (130, 135), (142, 142), (150, 152), (194, 194)],
    ),
    "hash.rs": (
        SRC / "hash.rs",
        "27962770eb7110ce1dbd61e00a9bc5fb1a4b397c3ec829220c63c03a09e13479",
        [(98, 100)],
    ),
    "merkle.rs": (
        SRC / "merkle.rs",
        "dbceaf976d885451ff1f3e05330c258249dcd972c47b6e3bc6365ea573f3a5d9",
        [(3, 4), (20, 27)],
    ),
    "compact.rs": (
        ENGINE / "compact/src/lib.rs",
        "b86457f9d7bfd9be2839b83c90b6903233607c3d1ebc128cc4cf77a0d742517e",
        [(8, 14), (632, 716), (753, 757), (773, 816)],
    ),
    "proof_hash.rs": (
        ENGINE / "proof-hash/src/lib.rs",
        "f45aa7b478af91fc4179589810b83743e976c47b4a7d2238776beedffe9495dc",
        [(9, 18), (24, 25), (194, 196), (208, 210), (221, 221), (223, 242), (259, 259)],
    ),
    "transcript.rs": (
        SRC / "transcript.rs",
        "bfa23cdbacf707c9991e6c39c96083a11166a2d42714de1085978ebc2aef17e7",
        [(10, 11), (14, 17), (23, 55), (64, 187), (189, 213), (259, 397)],
    ),
}

# These insertions occupy blanked lines. They cannot replace retained source.
# Both extra modules are opaque. Step::output and hash only let rustc typecheck the
# projected crate. This crate must never be linked or executed.
INSERT = {
    "merkle.rs": {6: b"pub fn hash_pair(_: &[u8], _: &[u8]) -> Digest { unreachable!() }"},
    "lib.rs": {9: b"mod compact; mod proof_hash;"},
    "proof_hash.rs": {
        1: b"use crate::compact;",
        28: b"pub fn hash(_: &Hash, _: &[u8]) -> Hash { unreachable!() }",
        211: b"    fn output(_: &[u8]) -> ([u8; 32], [u8; 32]) { unreachable!() }",
    },
    "transcript.rs": {
        9: b"use crate::merkle::{MerklePath, hash_pair};",
        12: b"use crate::{compact,proof_hash};",
    },
}


def project() -> dict:
    files = {}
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
    rust = ["--crate-type", "lib", "--crate-name", "rust_nonce", "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    inputs = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(inputs) == sorted(f"{name}:" for name in SOURCES),
            f"Unexpected projected dependency list: {inputs}")
    charon = [*flags["charon"], "--start-from", "crate::transcript",
              "--opaque", "crate::merkle::hash_pair", "--opaque", "crate::proof_hash", "--opaque", "crate::compact"]
    # Keep Read::default and Read::eq. The remaining derives are
    # unrelated to these methods and would pull formatting into this model.
    for trait in ("core::clone::Clone", "core::fmt::Debug", "core::marker::StructuralPartialEq",
                  "core::cmp::Eq"):
        charon.extend(["--exclude", "crate::transcript::{impl " + trait +
                       " for crate::transcript::Read}"])
    llbc = Path("rust_nonce.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete Charon output")
    lean = ["RustNonce" if arg == "RustRoster" else arg for arg in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    # Only Types and Funs are imported. Never import the axiom templates.
    dest = work / "RustNonce"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        # The pinned Lean discriminant macro generates a top-level instance
        # from the bare enum name. The WHIR unit defines the same error enum.
        # Rename just this identifier in our two generated modules, reversibly.
        raw = Path(name).read_bytes()
        old, new = b"VerifierError", b"TranscriptVerifierError"
        require(old in raw and new not in raw, "unexpected verifier error type")
        renamed = re.sub(rb"\bVerifierError\b", new, raw)
        require(renamed.count(new) == raw.count(old) and renamed.replace(new, old) == raw,
                "non-reversible error name projection")
        (dest / name).write_bytes(renamed)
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
    bridges = ("RustNonce/TypesExternal.lean", "RustNonce/FunsExternal.lean")
    evidence = {
        "scope": "Pinned verifier transcript items with explicit compact and proof_hash contracts",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "translation": translate(work, profile),
        "model": {p: digest(work / p) for p in ("RustNonce/Types.lean", "RustNonce/Funs.lean")},
        "handwritten": {p: digest(HERE / p) for p in bridges},
    }
    name = "nonce.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in ("RustNonce/Types.lean", "RustNonce/Funs.lean", name):
            run("diff", "-u", HERE / p, work / p)
    print("Transcript projection evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
