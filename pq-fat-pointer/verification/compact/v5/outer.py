#!/usr/bin/env python3
"""Translate and test the dependency-free production v5 outer module."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
ENGINE = HERE.parents[2] / "engine"
SOURCE = ENGINE / "src/flat/v5/outer.rs"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402


def check(work: Path, emit: bool) -> None:
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    flags = profile["flags"]
    os.chdir(work)

    # Same bytes as the module in v5::walk. No rewritten expressions or test shims.
    source = Path("rust_outer.rs")
    source.write_bytes(SOURCE.read_bytes())
    rust = ["--crate-name", "rust_outer", "--edition", "2024", "--target",
            profile["target"]["triple"], *flags["rustc"], str(source)]
    args = ["--crate-type", "lib", *rust]
    require(output("rustc", *args, "--emit=dep-info=-") == "rust_outer.rs:",
            "Expected one source file and no build-time inputs")
    run("rustc", "--test", *rust, "-o", "test_outer")
    run("./test_outer", "--test-threads=1")
    run("charon", "rustc", *flags["charon"], "--dest-file", "rust_outer.llbc", "--", *args)
    lean = [a if a != "RustRoster" else "RustOuter" for a in flags["aeneas"]]
    run("aeneas", *lean, "-dest", ".", "rust_outer.llbc")
    generated = Path("RustOuter.lean")
    evidence = {
        "scope": "Complete v5/outer.rs module with cfg(test) disabled, excluding the caller",
        "rust": args,
        "charon": flags["charon"],
        "aeneas": lean,
        "profile_sha256": digest(RUST / "extraction.toml"),
        "outer_rs": digest(source),
        "model": digest(generated),
    }
    Path("outer.json").write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for name in (generated.name, "outer.json"):
            run("diff", "-u", HERE / name, name)
    print("Outer evidence SHA-256", digest("outer.json"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
