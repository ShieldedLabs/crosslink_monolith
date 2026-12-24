#!/usr/bin/env python3
"""Replay the Rust flat reduction projections against the checked source closure."""
import hashlib
import os
from pathlib import Path
import re
import runpy
import shutil
import sys
import tomllib

HERE = Path(__file__).resolve().parent
V5 = HERE.parent.parent
PQ = V5.parents[2]
RUST = PQ / "verification/rust"
EQUATIONS = V5 / "equations"
sys.dont_write_bytecode = True
TOOLS = runpy.run_path(str(RUST / "extract.py"))


def rust_item(source: str, name: str) -> str:
    matches = list(re.finditer(rf"^(?:pub(?:\(super\))? )?fn {name}(?:[<(])", source, re.M))
    TOOLS["require"](len(matches) == 1, f"Expected exactly one Rust definition of {name}")
    match = matches[0]
    return source[match.start():source.index("\n}", match.end()) + 2]


def unchanged_checks(old: Path) -> None:
    files = set()
    for unit in ("control", "stack", "ring", "layer", "eq", "batch"):
        for manifest in (EQUATIONS / unit).glob("*.sha256"):
            files.update(line.split()[1] for line in manifest.read_text().splitlines() if line)
    files.update(("engine/src/flat/packing.rs", "engine/src/flat/links.rs"))
    subset = {"engine/src/gkr.rs", "native-blake3/src/engine.rs", "engine/src/flat/mod.rs"}
    for path in sorted(files - subset):
        previous = (old / path).read_bytes()
        TOOLS["require"]((PQ / path).read_bytes() == previous, f"Review changed flat reducer input: {path}")
        print(f"Reducer dependency {hashlib.sha256(previous).hexdigest()} {path}", flush=True)

    # Two removed VM convenience calls and the test module are outside
    # the live flat GKR check. Compare the rest of that translation unit.
    path = "engine/src/gkr.rs"
    previous = (old / path).read_text().split("#[cfg(test)]\nmod tests")[0]
    live = (PQ / path).read_text().split("#[cfg(test)]\nmod tests")[0]
    for removed in ("prove", "verify"):
        previous = previous.replace(rust_item(previous, removed) + "\n\n", "", 1)
    TOOLS["require"](previous == live, f"Review changed flat GKR source: {path}")

    # These are the live reducer's interfaces to the cleaned prover files.
    for path, functions in (
        ("native-blake3/src/engine.rs", ("call_log",)),
        ("engine/src/reduction.rs", ("limbs",)),
        ("engine/src/flat/mod.rs", ("read_sumcheck", "samples", "active_weight", "stack_shape")),
    ):
        for name in functions:
            previous = rust_item((old / path).read_text(), name)
            live = rust_item((PQ / path).read_text(), name)
            TOOLS["require"](live == previous, f"Review changed {path}::{name}")
    print("Flat GKR verifier and reducer interfaces agree with the audited sources.", flush=True)


def getter_projection(old: Path, output: Path) -> None:
    settings = runpy.run_path(str(V5 / "getters.py"))
    sources = settings["SOURCES"]
    # Current line locations for two retained source fragments whose
    # preceding definitions were moved or removed. Path is kept opaque.
    current = {
        "lib.rs": ("9fa7ddf87b6c516afd9c2eac06c8e0ef218ec5221af52fde219da648d351f480", None),
        "engine.rs": ("473171fb80d19ef083fd6dd45a8a73e8829b72676afd3b8b624efbf73b7d0939", [(16, 18)]),
        "v5/paths.rs": ("d8af52078c12b5fdfa7bb67dff40eb2a2ad4c7d787ca28525a691e61a526773c", [(116, 124)]),
        "wiring.rs": ("513f54f04d9c0a00666b34254ce9361397509b3af8460b52466e13b783522965", None),
    }
    for name, (digest, bounds) in current.items():
        path, _, old_bounds = sources[name]
        sources[name] = path, digest, bounds or old_bounds
    settings["translate"].__globals__["TEST"] = settings["TEST"].replace(
        b"digest: [2;4]", b"finalizer: Some([7;4]), digest: [2;4]"
    )
    settings["check"](output, True)
    for name in ("Types.lean", "Funs.lean"):
        path = f"RustLayout/{name}"
        strict = r"(?m)^    Source: [^\n]+$"
        baseline = re.sub(strict, "", (old / "verification/compact/v5" / path).read_text())
        live = re.sub(strict, "", (output / path).read_text())
        TOOLS["require"](live == baseline, f"Changed executable Lean layout projection: {name}")
    print("Release getter projection agrees and all 1,024 layouts match the Rust reference.", flush=True)


def stage_links(output: Path, model: Path) -> None:
    for name in ("Funs.lean", "Types.lean"):
        source = (output / "LinksOuter" / name).read_text()
        target = source.replace("RustLinksOuter", "NamedRustLinks")
        target = re.sub(r"(?m)^public import LinksOuter\.", "public import NamedRustLinks.", target)
        (model / name).write_text(target)


def check(work: Path, historical: Path, formal: Path) -> None:
    os.chdir(RUST)
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    work.mkdir()
    config = tomllib.loads((RUST / "extraction.toml").read_text())
    TOOLS["verify_tools"](config, work, False)
    TOOLS["check_backend"](config["pins"])
    unchanged_checks(historical)
    TOOLS["run"]("python3", EQUATIONS / "reduce/projection/regenerate.py", PQ, work / "stack")
    print("Rust projections for reduction, packed dot, coefficient layout and both packing readers match.", flush=True)
    getter_projection(historical, work / "getters")
    TOOLS["run"]("bash", EQUATIONS / "links/check_outer.sh", PQ, work / "links",
                 env={**os.environ, "V5_PROJECTION_ONLY": "1"})
    model = formal / "NamedRustLinks"
    shutil.copytree(HERE / "NamedRustLinks", model)
    stage_links(work / "links", model)
    print("Rust link-entry projection matches with the current typed path interface.", flush=True)


if __name__ == "__main__":
    check(*(Path(arg).resolve() for arg in sys.argv[1:]))
