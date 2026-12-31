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


def generate(out, native, crate, namespace, entries, config, write, *, reference=None, source_name="src/lib.rs"):
    out.mkdir()
    flags = config["flags"]
    os.chdir(out)
    source = Path(source_name)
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
    label = native.relative_to(ENGINE) if native.is_relative_to(ENGINE) else native.name
    print(f"{label} Rust source", tools["digest"](source))
    print(f"{namespace} Lean model", tools["digest"](model))


# Release ranges for the reviewed constructor projection. Its unchanged
# files, type stubs and translation flags come from the historical projector.
INSTANCE_SOURCES = {
    "lib.rs": ("9fa7ddf87b6c516afd9c2eac06c8e0ef218ec5221af52fde219da648d351f480",
               [(33, 33), (71, 71), (76, 78), (90, 94)]),
    "v5.rs": ("ffea91872e4c5dec7ed1f79ac76259e400aa63160f09e6cabb1f2386b669b1f1",
              [(5, 5), (7, 7), (10, 11), (23, 23), (38, 55), (57, 83),
               (208, 210), (212, 213), (219, 225), (230, 230)]),
    "v5/paths.rs": ("d8af52078c12b5fdfa7bb67dff40eb2a2ad4c7d787ca28525a691e61a526773c",
                    [(1, 264)]),
    "statement.rs": ("dd7a0e41478b620449c1e60aea9745d0315d1c585678b0bed7b75e030450ca67",
                     [(9, 13), (16, 22), (25, 29), (32, 35), (100, 119), (132, 132), (134, 153)]),
    "compact.rs": ("2bef12fc5f27b4223b557e719ddc7aa37dec3586bdf1a065de291b3f392c1463",
                   [(11, 13), (71, 89)]),
}


def instance(out: Path, config, write: bool) -> None:
    projector = runpy.run_path(str(HERE.parent / "instance.py"))
    sources = projector["SOURCES"]
    for name, (pin, ranges) in INSTANCE_SOURCES.items():
        sources[name] = (sources[name][0], pin, ranges)
    out.mkdir()
    projector["translate"](out, config)
    for name in ("Types.lean", "Funs.lean"):
        generated = out / "RustInstance" / name
        reference = HERE / "RustInstance" / name
        if write:
            shutil.copyfile(generated, reference)
        else:
            tools["run"]("cmp", reference, generated)
        print(f"RustInstance/{name} Lean model", tools["digest"](generated))


def read_comparison(out: Path, config, write: bool) -> None:
    projector = runpy.run_path(str(HERE / "read_projection.py"))
    verifier = ENGINE / "upstream/crates/verifier/src"
    pins = projector["project"](verifier, out)
    os.chdir(out)
    flags = config["flags"]
    args = ["--crate-type", "lib", "--crate-name", "rust_read", "--edition", "2024",
            "--target", config["target"]["triple"], *flags["rustc"], "lib.rs"]
    expected = sorted(f"{name}:" for name in ("lib.rs", *pins))
    tools["require"](sorted(tools["output"]("rustc", *args, "--emit=dep-info=-").splitlines())
                     == expected, "Unexpected read comparison dependency")
    llbc = "rust_read.llbc"
    tools["run"]("charon", "rustc", *flags["charon"], "--start-from", "crate::compare",
                 "--dest-file", llbc, "--", *args)
    aeneas = ["RustRead" if value == "RustRoster" else value for value in flags["aeneas"]]
    tools["run"]("aeneas", *aeneas, "-dest", ".", llbc)
    model = out / "RustRead.lean"
    if write:
        shutil.copyfile(model, HERE / model.name)
    else:
        tools["run"]("cmp", HERE / model.name, model)
    for name, digest in pins.items():
        print(f"Verifier {name} Rust source", digest)
    print("RustRead Lean model", tools["digest"](model))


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
             (), config, False, reference=HERE.parent / "RustBinding.lean", source_name="rust_binding.rs")
    instance(out / "instance", config, write)
    read_comparison(out / "read", config, write)
    message = out / "signer-message.rs"
    projector = runpy.run_path(str(HERE / "message_projection.py"))
    projector["project"](ENGINE, message)
    generate(out / "message", message, "rust_message", "RustMessage", ("--start-from", "crate::root"),
             config, write, source_name="src.rs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=lambda path: Path(path).resolve())
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(args.output, args.write)
