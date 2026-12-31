#!/usr/bin/env python3
"""Replay the flat Instance layout, including its HashLayout default methods."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
RUST = ROOT / "verification/rust"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# Preserve byte ranges and original line numbers. The unreferenced lane_log
# is a prover cache choice. No projection code supplies a getter body.
SOURCES = {
    "lib.rs": (
        "engine/src/flat/mod.rs",
        "f1a0d761c70b0ab3a5a77715db57c800583918414f8da905d836cd503b26dd20",
        [(54, 54), (80, 94), (102, 118), (125, 131)],
    ),
    "engine.rs": (
        "native-blake3/src/engine.rs",
        "9bf0e4af5cb903b29b7a59eb5252d805937c1e6d290fa8ebb40c3655e344c9cd", [(17, 19)],
    ),
    "verifier.rs": (
        "engine/upstream/crates/verifier/src/whir.rs",
        "9a2a1e068ae560c7e8a02f6f2f998caabeaee0fc2e865edc25487f4599deb90e", [(15, 15)],
    ),
    "hash.rs": (
        "engine/upstream/crates/verifier/src/hash.rs",
        "27962770eb7110ce1dbd61e00a9bc5fb1a4b397c3ec829220c63c03a09e13479", [(100, 100)],
    ),
    "witness.rs": (
        "engine/upstream/crates/prover/lean_vm_core/src/witness.rs",
        "3fa5d1776a287091df8a4997954294edd816073b26c85c85576399089b2ac788", [(17, 20)],
    ),
    "wiring.rs": (
        "engine/src/flat/wiring.rs",
        "bfd378bc70a5ecbfa31bbd4d8a0c57dbdc092509ebb2db21a92a2ebf74b8f9dd", [(8, 8), (12, 12)],
    ),
    "v5/paths.rs": (
        "engine/src/flat/v5/paths.rs",
        "ae1452bb2ebcf8989119cd5ab71d726ba94d6e78afcfde8e79f4790e215eaeda", [(106, 110)],
    ),
}

PRELUDE = b"""#![allow(dead_code)]
mod engine;
mod verifier;
mod hash;
mod witness;
mod wiring;
mod v5 { pub mod paths; }
use hash::Digest;
use witness::StackShape;
"""

# Tests are compiled separately from the production projection.
TEST = b"""
mod geometry;
#[test]
fn compare_getters() {
    let mut ctx = Instance {
        key: [1;4], paths: Vec::new(), seed: Digest([3;32]),
    };
    for n in 1..=1024 {
        ctx.paths.push(Path { pk: [n as u64;6], digest: [2;4], messages: [[5;2];3] });
        let s = ctx.shape();
        assert_eq!(ctx.active(), geometry::CALLS_PER_SIGNER * n);
        let actual = (ctx.log(), ctx.block_log(), ctx.groups(), ctx.high_log(), s.mu, s.n_lanes);
        assert_eq!(Some(actual), geometry::shape(n), "signers={n}");
        for x in [ctx.active(), 3 * ctx.groups()] {
            let p = x.next_power_of_two();
            assert_ne!(p, 0);
            assert_eq!(p.ilog2(), usize::BITS - 1 - p.leading_zeros());
        }
    }
    assert_eq!(0usize.checked_ilog2(), None);
    assert_eq!(geometry::shape(0), None);
    assert_eq!(geometry::shape(1025), None);
}
"""


def project() -> dict:
    files = {}
    Path("v5").mkdir()
    for name, (path, pin, ranges) in SOURCES.items():
        require(digest(ROOT / path) == pin, f"Review getter input {path}")
        lines = (ROOT / path).read_bytes().splitlines(keepends=True)
        keep = {i for start, end in ranges for i in range(start, end + 1)}
        insert = dict(enumerate(PRELUDE.splitlines(), start=1)) if name == "lib.rs" else {}
        require(1 <= min(keep) <= max(keep) <= len(lines) and keep.isdisjoint(insert),
                f"Invalid projection ranges for {path}")
        Path(name).write_bytes(b"".join(
            line if i in keep else insert.get(i, b"") + b"\n"
            for i, line in enumerate(lines[:max(keep)], start=1)))
        files[name] = dict(path=path, full=pin, retained=ranges, projection=digest(name))
    return files


def translate(work: Path, profile: dict) -> dict:
    projection = work / "projection"
    projection.mkdir()
    os.chdir(projection)
    inputs = project()
    flags = profile["flags"]
    rust = ["--edition", "2024", "--target", profile["target"]["triple"], *flags["rustc"]]
    args = ["--crate-type", "lib", "--crate-name", "rust_layout", *rust, "lib.rs"]
    deps = output("rustc", *args, "--emit=dep-info=-").splitlines()
    require(sorted(deps) == sorted(f"{name}:" for name in SOURCES), "Unexpected getter dependencies")
    # The standard-library body of next_power_of_two translates to an
    # explicit assertion, unsigned widening, ctlz and a wrapping shift.
    # ilog2 crosses Option<NonZeroUsize> representation internals in this
    # toolchain. Only its nonzero equation and zero failure are modeled.
    core = Path(output("rustc", "--print", "sysroot")) / "lib/rustlib/src/rust/library/core/src/num"
    macros = {"uint_macros.rs": "b2a9c6a570a44e56955c60ca0c5007f7318e27286e53d3b9180bb34c8064e506",
              "nonzero.rs": "e4a17973fbf0d8bd0a57a158867231bfcef5309e501d22a4f0fd62fb138ef880"}
    for name, pin in macros.items():
        require(digest(core / name) == pin, f"Review Rust integer behavior in {name}")
    charon = [*flags["charon"], "--opaque", "crate::v5::paths",
              "--include", "core::num::_::next_power_of_two",
              "--include", "core::num::_::checked_next_power_of_two"]
    llbc = Path("rust_layout.llbc")
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *args)
    require(not json.loads(llbc.read_text())["has_errors"], "Incomplete translation")
    lean = ["RustLayout" if a == "RustRoster" else a for a in flags["aeneas"]]
    lean.extend(["-split-files", "-all-computable"])
    run("aeneas", *lean, "-dest", ".", llbc)
    generated = {p.name: digest(p) for p in sorted(projection.glob("*.lean"))}
    require(set(generated) == {"Types.lean", "Funs.lean", "TypesExternal_Template.lean",
                               "FunsExternal_Template.lean"}, "Unexpected Aeneas outputs")
    dest = work / "RustLayout"
    dest.mkdir()
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_bytes(Path(name).read_bytes())
    geometry = ROOT / "engine/src/flat/v5/geometry.rs"
    Path("geometry.rs").write_bytes(geometry.read_bytes())
    Path("tests.rs").write_bytes(Path("lib.rs").read_bytes() + TEST)
    run("rustc", "--test", *rust, "tests.rs", "-o", "check_getters")
    run("./check_getters", "--test-threads=1")
    return dict(inputs=inputs, rust=args, core=macros, charon=charon, aeneas=lean,
                llbc=digest(llbc), generated=generated,
                differential=dict(test=digest("tests.rs"), first=digest("geometry.rs")))


def check(work: Path, emit: bool) -> None:
    require(work.is_absolute(), "Specify a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    cfg = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(cfg, work, False)
    check_backend(cfg["pins"])
    bridges = ("RustLayout/TypesExternal.lean", "RustLayout/FunsExternal.lean")
    evidence = dict(scope="Flat layout getters and stack shape on the constructor's Instance.",
                    projector_sha256=digest(__file__), profile_sha256=digest(RUST / "extraction.toml"),
                    translation=translate(work, cfg), handwritten={n: digest(HERE / n) for n in bridges})
    manifest = "getters.json"
    (work / manifest).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for name in ("RustLayout/Types.lean", "RustLayout/Funs.lean", manifest):
            run("diff", "-u", HERE / name, work / name)
    print("Getter evidence SHA-256", digest(work / manifest))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
