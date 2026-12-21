#!/usr/bin/env python3
"""Translate the entire v5 no_std crate with the pinned Charon and Aeneas."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
CRATE = HERE.parents[2] / "engine" / "compact"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402


def generate(work, write):
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    cfg = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(cfg, work, False)
    check_backend(cfg["pins"])
    flags = cfg["flags"]
    crate = cfg["crate"]
    source = Path("src/lib.rs")
    manifest = tomllib.loads((CRATE / "Cargo.toml").read_text())
    require(manifest["lib"]["name"] == crate["lib"] and
            manifest["package"]["edition"] == crate["edition"], "Unexpected crate settings")
    require(not any(k in manifest for k in ("features", "dependencies", "build-dependencies", "target"))
            and not (CRATE / "build.rs").exists(), "Review new inputs before extracting")
    crate["name"] = manifest["package"]["name"]
    os.chdir(work)
    source.parent.mkdir()
    source.write_bytes((CRATE / source).read_bytes())
    args = ["--crate-type", "lib", "--crate-name", crate["lib"], "--edition", crate["edition"],
            "--target", cfg["target"]["triple"], *flags["rustc"], str(source)]
    require(output("rustc", *args, "--emit=dep-info=-") == "src/lib.rs:",
            "Unexpected source or build-time dependency")
    run("rustc", *args, "-o", "librust_roster.rlib")
    run("charon", "rustc", *flags["charon"], "--dest-file", "rust_roster.llbc", "--", *args)
    run("aeneas", *flags["aeneas"], "-dest", ".", "rust_roster.llbc")
    generated = Path("RustRoster.lean")
    dest = HERE / generated.name
    if write:
        dest.write_bytes(generated.read_bytes())
    else:
        run("diff", "-u", dest, generated)
    evidence = {"profile": cfg, "digests": {str(p): digest(p)
                for p in [source, generated]}}
    Path("evidence.json").write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n")
    print("Translated entire v5 driver", digest(generated))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    generate(args.destination, args.write)
