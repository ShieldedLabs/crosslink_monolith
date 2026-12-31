#!/usr/bin/env python3
"""Regenerate the recursive quorum controller used by the checked gate model."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True


def replace_once(text: str, before: str, after: str) -> str:
    if text.count(before) != 1:
        raise ValueError(f"Changed or ambiguous projection boundary {before!r}")
    return text.replace(before, after, 1)


def project(source: str) -> str:
    before_row = source.index("const ROW: usize")
    after_row = source.index("pub(super) struct Path", before_row)
    first = source.index("fn add<'a>")
    finish = source.index("\nfn projection(", first)
    rows = replace_once(source[before_row:after_row], "type Row<'a> = [W<'a>; ROW];",
                        "type Row = [W; ROW];")
    body = source[first:finish]
    # The Rust borrow provenance belongs to the Builder interface. All
    # copied wire handles in this projection share that same Builder.
    body = replace_once(body, "fn add<'a>(b: &'a Builder, dst: &mut [W<'a>; 74], weight: W<'a>)",
                        "fn add(b: &Builder, dst: &mut [W; 74], weight: W)")
    body = replace_once(body, "fn quorum<'a>(b: &'a Builder, st: &Statement, rows: &[Row<'a>])",
                        "fn quorum(b: &Builder, st: &Statement, rows: &[Row])")
    # Aeneas's pinned iterator models lack the mutable Enumerate adapter
    # and the current core::iter::Step method. Visit the same indices in
    # order with equivalent checked integer loops. Keep all gate calls
    # and preserve the two original end conditions.
    body = replace_once(body, "    for (i, v) in dst.iter_mut().enumerate() {\n        let x = *v;",
                        "    let mut i = 0usize;\n    while i < dst.len() {\n        let x = dst[i];")
    body = replace_once(body, "*v = x + y + carry;", "dst[i] = x + y + carry;")
    body = replace_once(body, "carry = carry + (x + carry) * (y + carry);",
                        "carry = carry + (x + carry) * (y + carry);\n        i += 1;")
    body = replace_once(body, "    for i in 0..75 {", "    let mut i = 0usize;\n    while i < 75 {")
    body = replace_once(body, "borrow = borrow + (b.one() + x + borrow) * (y + borrow);",
                        "borrow = borrow + (b.one() + x + borrow) * (y + borrow);\n        i += 1;")
    return "mod ops;\nuse ops::{Builder, Statement, W};\n" + rows + body


def extract(root: Path, work: Path) -> None:
    rust = root / "verification/rust"
    tools = runpy.run_path(str(rust / "extract.py"))
    profile = tomllib.loads((rust / "extraction.toml").read_text())
    work.mkdir()
    os.chdir(rust)
    tools["verify_tools"](profile, work, False)
    tools["check_backend"](profile["pins"])
    os.chdir(work)
    source = root / "engine/src/flat/full/roster.rs"
    Path("src.rs").write_text(project(source.read_text()))
    Path("ops.rs").write_bytes((HERE / "ops.rs").read_bytes())
    flags = profile["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::quorum",
        "--opaque", "crate::ops", "--include", "crate::ops::Statement",
        "--dest-file", "quorum.llbc", "--", "--crate-type", "lib", "--crate-name",
        "rust_full_quorum", "--edition", "2024", "--target", profile["target"]["triple"],
        *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustFullQuorum", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", "generated", "quorum.llbc",
    )
    for name in ("Types.lean", "Funs.lean"):
        tools["run"]("cmp", HERE / "Quorum" / name, work / "generated" / name)
    print("The recursive quorum projection matches the checked Lean controller.", flush=True)


if __name__ == "__main__":
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(*(Path(arg).resolve() for arg in sys.argv[1:]))
