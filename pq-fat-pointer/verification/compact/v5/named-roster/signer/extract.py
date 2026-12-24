"""Regenerate the historical and current signer workers with the same tools."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

HERE = Path(__file__).resolve().parent
V5 = HERE.parents[1]
PQ = HERE.parents[4]
RUST = PQ / "verification/rust"
PROJECT = "verification/compact/v5/equations/links/wiring/outer"


def extract(pq: Path, out: Path, config: dict, tools: dict) -> None:
    out.mkdir()
    os.chdir(out)
    tools["run"]("python3", pq / PROJECT / "project.py", pq)
    flags = config["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::root",
        "--opaque", "crate::_::quad", "--opaque", "crate::_::chains",
        "--opaque", "crate::crosslink_lean::digits", "--dest-file", "rust_signature.llbc",
        "--", "--crate-type", "lib", "--crate-name", "rust_signature",
        "--edition", "2024", "--target", config["target"]["triple"], *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustSignature", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", ".", "rust_signature.llbc",
    )


def main(old: Path, work: Path) -> None:
    sys.dont_write_bytecode = True
    tools = runpy.run_path(str(RUST / "extract.py"))
    cfg = tomllib.loads((RUST / "extraction.toml").read_text())
    os.chdir(RUST)
    tools["verify_tools"](cfg, work, False)
    extract(old, work / "historical", cfg, tools)
    extract(PQ, work / "release", cfg, tools)
    for unit in ("Types.lean", "Funs.lean"):
        tools["run"]("cmp", old / PROJECT / "RustSignature" / unit, work / "historical" / unit)
    tools["run"](
        "python3", HERE / "assemble.py", work / "release", work / "historical",
        work / "NamedWorker.lean",
    )
    tools["run"]("cmp", HERE / "NamedWorker.lean", work / "NamedWorker.lean")


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))
