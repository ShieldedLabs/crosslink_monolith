#!/usr/bin/env python3
"""Regenerate the checked standalone WHIR controller, folding, batching and final checks."""
import argparse
import json
import os
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
VERIFIER = HERE.parents[2] / "engine/upstream/crates/verifier/src"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# The host implementation is pinned for review, not translated by this script.
# Each algorithm module is used byte for byte. Only the tiny root changes.
PINS = {
    "whir.rs": "9a2a1e068ae560c7e8a02f6f2f998caabeaee0fc2e865edc25487f4599deb90e",
    "whir/checked.rs": "f6abbf51af963ad309da043181be50c0ff55d94b459d2f15d4c9a8e8b615e548",
    "whir/checked_host.rs": "b98959465ac06e6b72134efff0fab03e20835a317b7d3ba7dbc0d8f1c8e26096",
    "whir/checked_fold.rs": "20b4db699d7ccaef2f3f7fec46d4bfcd67b9b1f8c63d8af41bb14575ac36e3f5",
    "whir/checked_rows.rs": "bb94b649e4a01ddd173ef23d010fbc693d77f11909134e6e38ad93b289e728a1",
    "field.rs": "bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6",
}


def translate(root, profile, module, namespace):
    crate = "rust_" + module
    directory = root / crate
    directory.mkdir()
    os.chdir(directory)
    name = module + ".rs"
    Path(name).write_bytes((VERIFIER / "whir" / name).read_bytes())
    sources = ["lib.rs", name]
    flags = profile["flags"]
    charon = [*flags["charon"], "--start-from", "crate::" + module]
    if module == "checked":
        # The only item imported from super is the original grinding bit count.
        line = (VERIFIER / "whir.rs").read_bytes().splitlines(keepends=True)[24]
        require(line == b"pub const QUERY_GRINDING_BITS: u32 = 17;\n", "Grinding constant drift")
        Path("lib.rs").write_bytes(line + b"mod checked;\n")
    else:
        # The separately extracted field is bound by the two External modules.
        Path("field.rs").write_bytes((VERIFIER / "field.rs").read_bytes())
        Path("lib.rs").write_text(f"mod field;\nmod {module};\n")
        sources.append("field.rs")
        charon += ["--opaque", "crate::field"]
        if module == "checked_fold":
            # Expose the actual u64 newtype for native .0 accesses.
            charon += ["--include", "crate::field::K"]
    rust = ["--crate-type", "lib", "--crate-name", crate, "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    names = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(names) == sorted(x + ":" for x in sources), str(names))
    llbc = crate + ".llbc"
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(Path(llbc).read_text())["has_errors"], "Charon translation failed")
    lean = [namespace if s == "RustRoster" else s for s in flags["aeneas"]]
    lean += ["-split-files", "-all-computable"]
    run("aeneas", *lean, "-dest", ".", llbc)
    original = {p.name: digest(p) for p in sorted(directory.glob("*.lean"))}
    expected = {"Types.lean", "Funs.lean"}
    if module != "checked":
        expected |= {"TypesExternal_Template.lean", "FunsExternal_Template.lean"}
    require(set(original) == expected, "Unexpected generated files")
    dest = root / namespace
    dest.mkdir()
    # The templates contain axioms and never become Lean inputs.
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_bytes(Path(name).read_bytes())
    return {"inputs": {s: digest(s) for s in sources}, "rust": rust, "charon": charon,
            "aeneas": lean, "llbc": digest(llbc), "raw": original}


def check(work, emit):
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    for path, pin in PINS.items():
        require(digest(VERIFIER / path) == pin, f"Unreviewed source {path}")
    stages = [("checked", "RustChecked"), ("checked_rows", "RustCheckedRows"),
              ("checked_fold", "RustCheckedFold")]
    models = [f"{ns}/{kind}.lean" for _, ns in stages for kind in ("Types", "Funs")]
    links = [f"{ns}/{kind}External.lean" for _, ns in stages[1:] for kind in ("Types", "Funs")]
    evidence = {
        "scope": "Checked standalone WHIR generic controller, query weights, row folds, batch and residual checks",
        "sources": PINS,
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "passes": {ns: translate(work, profile, m, ns) for m, ns in stages},
        "model": {p: digest(work / p) for p in models},
        "reviewed_bridges": {p: digest(HERE / p) for p in links},
    }
    name = "whir_checked.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in [*models, name]:
            run("diff", "-u", HERE / p, work / p)
    print("Checked driver evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
