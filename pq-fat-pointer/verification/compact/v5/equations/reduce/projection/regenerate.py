#!/usr/bin/env python3
"""Regenerate the extracted flat reduction and packing controllers."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tomllib

sys.dont_write_bytecode = True

HERE = Path(__file__).resolve().parent
EQUATIONS = HERE.parents[1]
UNITS = {
    "dot": ("packing/dot/Dot", "RustPackDot"),
    "coefficient": ("packing/coefficient/Coeff", "RustCoefficientInput"),
    "tape": ("packing/tape/VerifyTape", "RustPackTape"),
    "points": ("packing/points/Points", "RustPackPoints"),
    "reduce": ("reduce/Reduce", "RustReduceStack"),
}


def item(src, name):
    match = re.search(rf"^(?:(?:pub(?:\(super\))?) )?fn {name}(?:[<(])", src, re.M)
    if match is None:
        raise ValueError(f"missing Rust function {name}")
    end = src.index("\n}", match.end()) + 2
    return src[match.start():end] + "\n"


def substitute(src, needle, replacement):
    if src.count(needle) != 1:
        raise ValueError(f"source changed at {needle!r}")
    return src.replace(needle, replacement, 1)


def project(root, unit):
    directory = root / "engine/src/flat"
    source = (directory / "packing.rs").read_text()
    prelude = (HERE / unit / "prelude.rs").read_text()
    if unit == "dot":
        return prelude + "\n" + substitute(item(source, "packed_dot"), "pub(super)", "pub")
    if unit == "coefficient":
        return prelude + "pub " + item(source, "coefficients")
    if unit == "tape":
        verify = substitute(item(source, "verify"), "pub(super)", "pub")
        verify = substitute(verify, "coefficients(ctx, opening, eq_table_checked)",
                            "coefficients(ctx, opening)")
        return prelude + item(source, "append_point") + "\n" + verify
    if unit == "points":
        verify = substitute(item(source, "verify_points"), "pub(super)", "pub")
        return (prelude + item(source, "append_point") + "\n" +
                item(source, "opening_claims") + "\n" + verify)

    # Name the returned closure's environment. Both the captured fields
    # and its function body are checked before this representation change.
    source = (directory / "mod.rs").read_text()
    prefix, suffix = prelude.split("\nfn basis_at", 1)
    body = item(source, "reduce_stack")
    body = substitute(body, "impl Fn(&[verifier::E]) -> verifier::E + use<C>", "Basis")
    body = substitute(body, "super::gkr::verify_scaled", "gkr::verify_scaled")
    closure = ("    let basis = move |x: &[verifier::E]| {\n"
               "        batch_slice(a, weight(x), &claims, |(p, _)| claim_eq(p, x))\n"
               "    };")
    body = substitute(body, closure, "    let basis = Basis { a, weight, claims };")
    return prefix + body + "\nfn basis_at" + suffix


def run(root, out, unit, flags):
    path, namespace = UNITS[unit]
    folder = out / unit
    folder.mkdir(parents=True)
    (folder / "src.rs").write_text(project(root, unit))
    shutil.copyfile(HERE / unit / "ops.rs", folder / "ops.rs")
    charon = ["charon", "rustc", "--preset=aeneas"]
    if flags["sysroot"] is not None:
        charon.extend(("--sysroot", flags["sysroot"]))
    for key in ("start_from", "opaque", "include"):
        for entry in flags[key]:
            charon.extend(("--" + key.replace("_", "-"), entry))
    charon.extend(("--dest-file", "generated.llbc", "--", "--crate-name", flags["crate"],
                   "--crate-type", "lib", "--edition", "2024", "src.rs"))
    subprocess.run(charon, cwd=folder, check=True)
    generated = Path(path).name
    subprocess.run(["aeneas", "-backend", "lean", "-no-progress-bar", "-loops-to-rec", "-dest", generated,
                    "-split-files", "-namespace", namespace, "generated.llbc"],
                   cwd=folder, check=True)
    for name in ("Types", "Funs"):
        extracted = (folder / generated / (name + ".lean")).read_text()
        extracted = re.sub(r"^public import Generated\.", "public import " + generated + ".", extracted, flags=re.M)
        if unit == "reduce" and name == "Funs":
            extracted = substitute(extracted, "namespace RustReduceStack\n",
                                  "namespace RustReduceStack\nvariable [Callbacks]\n")
        reference = EQUATIONS / path / (name + ".lean")
        if extracted != reference.read_text():
            delta = folder / (name + ".expected.lean")
            shutil.copyfile(reference, delta)
            raise SystemExit(f"generated {unit} {name} differs; compare with {delta}")


if __name__ == "__main__":
    root, out = map(lambda x: Path(x).resolve(), sys.argv[1:3])
    rust = EQUATIONS.parents[2] / "rust"
    sys.path.insert(0, str(rust))
    from extract import verify_tools

    os.chdir(rust)
    verify_tools(tomllib.loads((rust / "extraction.toml").read_text()), out, False)
    flags = json.loads((HERE / "flags.json").read_text())
    arguments = sys.argv[3:]
    for unit in [name for name in arguments if name != "--links"] or UNITS:
        run(root, out, unit, flags[unit])
    if "--links" in arguments:
        subprocess.run(["bash", HERE / "check_links.sh", root, out / "links"], check=True)
