#!/usr/bin/env python3
"""Re-extract the normalized child transcript squeeze from the current engine."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
replace_once = runpy.run_path(str(HERE / "project_quorum.py"))["replace_once"]


def project(source: str) -> str:
    first = source.index("    fn squeeze(")
    end = source.index("\n    fn observe(", first)
    body = source[first:end]
    # W is interpreted as a 64-bit word at its gate interface. Other
    # Reader fields do not participate in the method. Aeneas lacks the
    # RangeToInclusive view, so use the identical exclusive bound.
    body = replace_once(body, "-> H<'a>", "-> H")
    body = replace_once(body, "&blocks[..=self.pending.len() / 2]",
                        "&blocks[..self.pending.len() / 2 + 1]")
    return (
        "mod ops;\nuse ops::{Builder,hash,proof_hash};\n\n"
        "type H = [u64;4];\nstruct Reader {\n"
        "    b: Builder,\n    cv: H,\n    pending: Vec<H>,\n}\n\n"
        "impl Reader {\n" + body.rstrip() + "\n}\n"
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
    source = root / "engine/src/flat/full/transcript.rs"
    Path("src.rs").write_text(project(source.read_text()))
    proof_hash = (root / "engine/proof-hash/src/lib.rs").read_text()
    start = proof_hash.index("const fn domain(")
    end = proof_hash.index("\npub const LEAF:", start)
    key_line = "pub const STEP: Hash = domain(b\"Crosslink/v3/FS/step\");"
    if proof_hash.count(key_line) != 1:
        raise ValueError("The transcript step key no longer matches the verified domain")
    declarations = "pub type Hash = [u8; 32];\n" + proof_hash[start:end] + "\n" + key_line
    stub = (HERE / "reader_ops.rs").read_text()
    Path("ops.rs").write_text(replace_once(stub, "// STEP_DOMAIN", declarations))
    flags = profile["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::_::squeeze",
        "--opaque", "crate::ops", "--dest-file", "reader.llbc", "--", "--crate-type", "lib",
        "--crate-name", "rust_full_reader", "--edition", "2024", "--target",
        profile["target"]["triple"], *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustFullReader", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", "generated", "reader.llbc",
    )
    # Parameterize the translation by the semantics of its opaque keyed
    # compression. No statement in the generated control flow is changed.
    funs = work / "generated/Funs.lean"
    funs.write_text(replace_once(funs.read_text(), "namespace RustFullReader\n",
                                 "namespace RustFullReader\nvariable [BlockHash]\n"))
    for name in ("Types.lean", "Funs.lean"):
        tools["run"]("cmp", HERE / "Reader" / name, work / "generated" / name)
    print("The recursive transcript squeeze projection matches checked Lean.", flush=True)


if __name__ == "__main__":
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(*(Path(arg).resolve() for arg in sys.argv[1:]))
