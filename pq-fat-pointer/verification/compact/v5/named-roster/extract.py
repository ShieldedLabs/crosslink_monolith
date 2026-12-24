#!/usr/bin/env python3
"""Extract the unmodified portable release verifier and its dependencies."""
import argparse
import os
from pathlib import Path
import runpy
import shutil
import sys
import tomllib

HERE = Path(__file__).resolve().parent
VERIFY = HERE.parents[2]
RUST = VERIFY / "rust"
ENGINE = VERIFY.parent / "engine"
sys.dont_write_bytecode = True
tools = runpy.run_path(str(RUST / "extract.py"))


def generate(out, native, crate, namespace, entries, config, write, *, reference=None):
    out.mkdir()
    flags = config["flags"]
    os.chdir(out)
    source = Path("src/lib.rs") if reference is None else Path(f"{crate}.rs")
    source.parent.mkdir(exist_ok=True)
    shutil.copyfile(native, source)
    args = ["--crate-type", "lib", "--crate-name", crate, "--edition", "2024",
            "--target", config["target"]["triple"], *flags["rustc"], str(source)]
    tools["require"](tools["output"]("rustc", *args, "--emit=dep-info=-") == f"{source}:",
                     f"Unexpected dependency in {native}")
    llbc = f"{crate}.llbc"
    tools["run"]("charon", "rustc", *flags["charon"], *entries, "--dest-file", llbc,
                 "--", *args)
    aeneas = list(flags["aeneas"])
    aeneas[aeneas.index("-namespace") + 1] = namespace
    tools["run"]("aeneas", *aeneas, "-dest", ".", llbc)
    model = Path(f"{namespace}.lean")
    reference = reference or HERE / model.name
    if write:
        shutil.copyfile(model, reference)
    else:
        tools["run"]("cmp", reference, model)
    print(f"{native.relative_to(ENGINE)} Rust source", tools["digest"](source))
    print(f"{namespace} Lean model", tools["digest"](model))


def extract(out: Path, write: bool) -> None:
    out.mkdir()
    os.chdir(RUST)
    config = tomllib.loads((RUST / "extraction.toml").read_text())
    tools["verify_tools"](config, out, False)
    tools["check_backend"](config["pins"])
    generate(out / "verifier", ENGINE / "compact/src/lib.rs", "rust_roster", "RustRoster",
             ("--start-from", "crate::verify_for"), config, write)
    generate(out / "paths", ENGINE / "src/flat/v5/paths.rs", "rust_paths", "RustPaths",
             ("--start-from", "crate::read_vec", "--include", "crate::read"), config, write)
    generate(out / "statement", ENGINE / "src/flat/v5/decode.rs", "rust_decode", "RustDecode",
             ("--start-from", "crate::statement"), config, write)
    generate(out / "binding", ENGINE / "src/flat/v5/binding.rs", "rust_binding", "RustBinding",
             (), config, False, reference=HERE.parent / "RustBinding.lean")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=lambda path: Path(path).resolve())
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(args.output, args.write)
