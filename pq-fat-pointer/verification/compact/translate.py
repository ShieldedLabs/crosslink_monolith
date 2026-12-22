#!/usr/bin/env python3
"""Translate the actual Rust crate, retaining the already-proved roster prefix."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parent / "rust"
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
    original = source.read_bytes()
    model = Path("proofs/RustRoster.lean").read_bytes()
    tail = b"end RustRoster\n"
    require(model.endswith(tail), "unexpected end of pilot module")
    os.chdir(work)
    source.parent.mkdir()
    source.write_bytes(original + b"\n" + (HERE / "driver.rs").read_bytes())
    args = ["--crate-type", "lib", "--crate-name", crate["lib"], "--edition", crate["edition"],
            "--target", cfg["target"]["triple"], *flags["rustc"], str(source)]
    require(output("rustc", *args, "--emit=dep-info=-") == "src/lib.rs:",
            "Unexpected source or build-time dependency")
    run("rustc", *args, "-o", "librust_roster.rlib")
    run("charon", "rustc", *flags["charon"], "--dest-file", "rust_roster.llbc", "--", *args)
    run("aeneas", *flags["aeneas"], "-dest", ".", "rust_roster.llbc")
    complete = Path("RustRoster.lean").read_bytes()
    prefix = model.removesuffix(tail)
    require(complete.startswith(prefix) and complete.endswith(tail),
            "Translated roster changed. Do not reuse the pilot proofs.")
    header = prefix.split(b"/-- [rust_roster::u16_at]", 1)[0]
    require(header != prefix, "missing start of roster definitions")
    # Reopen exactly the same namespace and reuse the unchanged declarations
    # via import. The generated suffix, including all driver calls, is verbatim.
    preamble = header.replace(b"public import Aeneas\n", b"public import RustRoster\n")
    generated = Path("RustCompact.lean")
    generated.write_bytes(preamble + complete[len(prefix):])
    dest = HERE / generated.name
    if write:
        dest.write_bytes(generated.read_bytes())
    else:
        run("diff", "-u", dest, generated)
    evidence = {"profile": cfg, "digests": {str(p): digest(p)
                for p in [source, Path("RustRoster.lean"), generated]}}
    Path("evidence.json").write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n")
    print("Verified roster prefix and translated compact model", digest(generated))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    generate(args.destination, args.write)
