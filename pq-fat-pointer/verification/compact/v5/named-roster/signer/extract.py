"""Regenerate the historical and current signer workers with the same tools."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

HERE = Path(__file__).resolve().parent
PQ = HERE.parents[4]
RUST = PQ / "verification/rust"
LINKS = "verification/compact/v5/equations/links"
PROJECT = f"{LINKS}/wiring/outer"


def extract(pq: Path, out: Path, config: dict, tools: dict) -> None:
    out.mkdir()
    os.chdir(out)
    tools["run"]("python3", pq / PROJECT / "project.py", pq)
    flags = config["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::root",
        "--opaque", "crate::_::quad", "--opaque", "crate::_::chains",
        "--opaque", "crate::crate::signature_trace::digits", "--dest-file", "rust_signature.llbc",
        "--", "--crate-type", "lib", "--crate-name", "rust_signature",
        "--edition", "2024", "--target", config["target"]["triple"], *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustSignature", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", ".", "rust_signature.llbc",
    )


def check_shared_worker(old: Path) -> None:
    wiring = "engine/src/flat/wiring.rs"
    old_text = (old / wiring).read_text()
    release_text = (PQ / wiring).read_text()

    def section(text: str, start: str, stop: str) -> str:
        first = text.index(start)
        return text[first:text.index(stop, first)]

    for start, stop in (
        ("struct Evaluation", "struct Builder"),
        ("struct Weights", "pub fn evaluate("),
        ("pub(super) fn evaluate_with(", "#[cfg(test)]\nmod tests"),
    ):
        old_section = section(old_text, start, stop)
        new_section = section(release_text, start, stop)
        if stop == "pub fn evaluate(":
            # A test-only attribute on the following helper is outside the worker.
            new_section = new_section.removesuffix("#[cfg(test)]\n")
        if old_section != new_section:
            raise ValueError(f"Changed shared worker section {start!r}")
    print("The release evaluator, weight windows and batch dispatch match the historical Rust source.")



def main(old: Path, work: Path) -> None:
    sys.dont_write_bytecode = True
    tools = runpy.run_path(str(RUST / "extract.py"))
    cfg = tomllib.loads((RUST / "extraction.toml").read_text())
    os.chdir(RUST)
    tools["verify_tools"](cfg, work, False)
    check_shared_worker(old)
    tools["run"](
        "bash", PQ / LINKS / "check_rounds.sh", PQ, work / "rounds",
        env={**os.environ, "V5_PROJECTION_ONLY": "1"},
    )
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
