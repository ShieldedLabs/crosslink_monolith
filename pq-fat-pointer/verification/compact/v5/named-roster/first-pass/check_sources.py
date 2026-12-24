#!/usr/bin/env python3
"""Check that the historical first-pass proofs describe the release sources."""
import hashlib
import os
from pathlib import Path
import re
import runpy
import sys
import tomllib

HERE = Path(__file__).resolve().parent
V5 = HERE.parent.parent
RUST = V5.parents[1] / "rust"
ENGINE = V5.parents[2] / "engine"
sys.dont_write_bytecode = True
TOOLS = runpy.run_path(str(RUST / "extract.py"))

COMPACT = "62cf8e6db6a8eeaddee5a275ef7b6ff3c09736d4a272ef2764eec3addd58a2b4"
CALLERS = "ffea91872e4c5dec7ed1f79ac76259e400aa63160f09e6cabb1f2386b669b1f1"
MOVED = {
    "walk": {"lib.rs": (COMPACT, [(179, 182), (184, 184)]), "v5.rs": (CALLERS, None)},
    "adapters": {"lib.rs": (COMPACT, [(723, 747)]), "v5.rs": (CALLERS, None)},
    "exit": {"v5.rs": (CALLERS, None)},
    "equations": {"lib.rs": (COMPACT, [(179, 184)]), "v5.rs": (CALLERS, None)},
    "nonce": {"compact.rs": (COMPACT, [(8, 14), (635, 719), (756, 760), (776, 819)])},
}


def strip_locations(lean: str) -> str:
    return re.sub(r"(?m)^    Source: [^\n]+$", "", lean)


def projection(name: str, model: str, work: Path, old: Path, config: dict) -> None:
    g = runpy.run_path(str(V5 / (name + ".py")))
    for file, (pin, ranges) in MOVED[name].items():
        live, _, old_ranges = g["SOURCES"][file]
        g["SOURCES"][file] = live, pin, ranges if ranges is not None else old_ranges
    work.mkdir()
    g["translate"](work, config)
    for file in ("Types.lean", "Funs.lean"):
        want = strip_locations((old / model / file).read_text())
        found = strip_locations((work / model / file).read_text())
        TOOLS["require"](want == found, f"Changed executable Lean projection in {model}/{file}")
    print(f"{model} matches the checked projection after removing source locations", flush=True)


def compact_hash_and_tape(old_engine: Path) -> None:
    # Roster tree code uses a different leaf width in this release.
    # The shared compressor and all proof-hash / tape helpers are identical.
    old = (old_engine / "compact/src/lib.rs").read_bytes()
    live = (ENGINE / "compact/src/lib.rs").read_bytes()
    def part(source: bytes, start: bytes, stop: bytes | None = None) -> bytes:
        i = source.index(start)
        return source[i:] if stop is None else source[i:source.index(stop, i)]

    TOOLS["require"](hashlib.sha256(live).hexdigest() == COMPACT,
                     "Unreviewed compact verifier source")
    for a, b in (
        (part(old, b"type Words", b"fn derive("), part(live, b"type Words", b"fn context_key(")),
        (part(old, b"type Parts"), part(live, b"type Parts")),
    ):
        TOOLS["require"](a == b, "Changed BLAKE3 or proof transcript helper")
        print("BLAKE3 or proof transcript source fragment", hashlib.sha256(a).hexdigest(), flush=True)


def check(work: Path, old: Path) -> None:
    work.mkdir()
    config = tomllib.loads((RUST / "extraction.toml").read_text())
    os.chdir(RUST)
    TOOLS["verify_tools"](config, work, False)
    TOOLS["check_backend"](config["pins"])
    old_v5 = old / "pq-fat-pointer/verification/compact/v5"
    old_engine = old / "pq-fat-pointer/engine"
    compact_hash_and_tape(old_engine)
    for name, model in (("walk", "RustWalk"), ("adapters", "RustAdapters"), ("nonce", "RustNonce"),
                        ("equations", "RustEquations")):
        projection(name, model, work / name, old_v5, config)

    projection("exit", "RustExit", work / "exit", old_v5, config)

    entry = runpy.run_path(str(V5 / "entry.py"))
    engine = tomllib.loads((ENGINE / "Cargo.toml").read_text())
    library = tomllib.loads((ENGINE / "compact/Cargo.toml").read_text())
    TOOLS["require"](engine["dependencies"]["compact"] ==
                     {"package": "crosslink-compact", "path": "compact"} and
                     library["package"]["name"] == "crosslink-compact" and
                     library["lib"]["name"] == "rust_roster" and
                     engine["package"]["edition"] == library["package"]["edition"] == "2024",
                     "Review compact dependency before linking the release caller")
    translate = entry["translate"]
    translate.__globals__.update(V5_PIN=CALLERS, COMPACT_PIN=COMPACT)
    (work / "entry").mkdir()
    translate(work / "entry", config)
    for file in ("Types.lean", "Funs.lean"):
        want = strip_locations((old_v5 / "RustEntry" / file).read_text())
        found = strip_locations((work / "entry/RustEntry" / file).read_text())
        TOOLS["require"](want == found, f"Changed executable Lean projection in RustEntry/{file}")
    print("RustEntry matches the checked projection after removing source locations", flush=True)

    controllers = runpy.run_path(str(V5 / "controllers.py"))
    for name in ("geometry", "level", "intro", "phase", "outer", "binding"):
        output = work / name
        controllers["translate"](output, name, config, True)
        for path in ("Rust" + name.capitalize() + ".lean", name + ".json"):
            TOOLS["run"]("cmp", old_v5 / path, output / path)
    runpy.run_path(str(V5 / "whir_config.py"))["check"](work / "whir-config", False)
    runpy.run_path(str(V5 / "whir_checked.py"))["check"](work / "whir-checked", False)
    runpy.run_path(str(V5 / "dispatch.py"))["check"](work / "whir-dispatch", False)


if __name__ == "__main__":
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
