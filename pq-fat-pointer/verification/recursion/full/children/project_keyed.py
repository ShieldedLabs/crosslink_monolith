#!/usr/bin/env python3
"""Re-extract the full recursive keyed BLAKE3 scheduler and call frame."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
replace_once = runpy.run_path(str(HERE / "project_quorum.py"))["replace_once"]


def project(source: str, proof_hash: str) -> str:
    first = source.index("fn call<")
    last = source.index("/// Both roster", first)
    call = source[first:last]
    first = source.index("pub(super) fn keyed<")
    last = source.index("fn subtree<", first)
    keyed = source[first:last]

    # Interpret each wire at the compression boundary as its narrow
    # u64 value. Passing the wire to builder() retains builder selection
    # in the projection while treating its borrow provenance as opaque.
    call = replace_once(call, "fn call<'a>(cv: H<'a>, m: Block<'a>, counter: u64, count: usize, flags: u64) -> Block<'a>",
                        "fn call(cv: H, m: Block, counter: u64, count: usize, flags: u64) -> Block")
    call = replace_once(call, "cv[0].builder()", "builder(cv[0])")
    keyed = replace_once(keyed, "pub(super) fn keyed<'a>(key: &[u8; 32], input: &[Block<'a>]) -> Block<'a>",
                         "pub fn keyed(key: &[u8; 32], input: &[Block]) -> Block")
    keyed = replace_once(keyed, "input[0][0].builder()", "builder(input[0][0])")
    # The backend handles the two bound comparisons for an inclusive range.
    keyed = replace_once(keyed, "(1..=16).contains(&input.len())", "input.len() >= 1 && input.len() <= 16")

    start = proof_hash.index("const START: u8")
    end = proof_hash.index("#[derive(Clone, Copy)]", start)
    flags = proof_hash[start:end]
    return (
        "mod ops;\nuse ops::{builder,constant,low};\ntype H = [u64; 4];\n"
        "type Block = [u64; 8];\nmod proof_hash {\n" + flags + "}\n" + call + keyed
    )


def extract(root: Path, work: Path) -> None:
    rust = root / "verification/rust"
    tools = runpy.run_path(str(rust / "extract.py"))
    profile = tomllib.loads((rust / "extraction.toml").read_text())
    work.mkdir()
    os.chdir(rust)
    tools["verify_tools"](profile, work, False)
    tools["check_backend"](profile["pins"])
    os.chdir(work)
    native = (root / "engine/src/flat/full/hash.rs").read_text()
    proof_hash = (root / "engine/proof-hash/src/lib.rs").read_text()
    Path("src.rs").write_text(project(native, proof_hash))
    Path("ops.rs").write_bytes((HERE / "keyed_ops.rs").read_bytes())
    flags = profile["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::keyed",
        "--opaque", "crate::ops", "--dest-file", "keyed.llbc", "--", "--crate-type", "lib",
        "--crate-name", "rust_full_keyed", "--edition", "2024", "--target",
        profile["target"]["triple"], *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustFullKeyed", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", "generated", "keyed.llbc",
    )
    funs = work / "generated/Funs.lean"
    funs.write_text(replace_once(funs.read_text(), "namespace RustFullKeyed\n",
                                 "namespace RustFullKeyed\nvariable [Compress]\n"))
    for name in ("Types.lean", "Funs.lean"):
        tools["run"]("cmp", HERE / "Keyed" / name, work / "generated" / name)
    print("The full recursive keyed hash projection matches checked Lean.", flush=True)


if __name__ == "__main__":
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(*(Path(arg).resolve() for arg in sys.argv[1:]))
