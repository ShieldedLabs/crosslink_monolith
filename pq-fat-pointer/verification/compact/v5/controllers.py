#!/usr/bin/env python3
"""Translate and test the standalone modules called by the v5 reader."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
READER = HERE.parents[2] / "engine/src/flat/v5"
MODULES = ("geometry", "level", "intro", "phase", "outer", "binding", "decode", "paths")
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402


def translate(work: Path, name: str, profile: dict, emit: bool) -> None:
    work.mkdir()
    os.chdir(work)
    flags = profile["flags"]
    crate = "rust_" + name
    model = "Rust" + name.capitalize()
    # These modules have no external imports or build scripts. The caller,
    # cfg(test) code and native callback implementations lie outside this unit.
    source = Path(crate + ".rs")
    source.write_bytes((READER / (name + ".rs")).read_bytes())
    rust = ["--crate-name", crate, "--edition", "2024", "--target",
            profile["target"]["triple"], *flags["rustc"], str(source)]
    args = ["--crate-type", "lib", *rust]
    require(output("rustc", *args, "--emit=dep-info=-") == f"{source}:",
            "Expected one source file and no build-time inputs")
    run("rustc", "--test", *rust, "-o", "test_" + name)
    run("./test_" + name, "--test-threads=1")
    run("charon", "rustc", *flags["charon"], "--dest-file", crate + ".llbc", "--", *args)
    lean = [model if a == "RustRoster" else a for a in flags["aeneas"]]
    run("aeneas", *lean, "-dest", ".", crate + ".llbc")
    generated = Path(model + ".lean")
    evidence = {
        "scope": f"Complete v5/{name}.rs module with cfg(test) disabled, excluding the caller",
        "rust": args,
        "charon": flags["charon"],
        "aeneas": lean,
        "profile_sha256": digest(RUST / "extraction.toml"),
        name + "_rs": digest(source),
        "model": digest(generated),
    }
    manifest = Path(name + ".json")
    manifest.write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for path in (generated, manifest):
            run("diff", "-u", HERE / path, path)
    print(name.capitalize(), "evidence SHA-256", digest(manifest))


def check(work: Path, emit: bool) -> None:
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    for name in MODULES:
        translate(work / name, name, profile, emit)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
