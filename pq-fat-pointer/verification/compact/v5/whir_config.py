#!/usr/bin/env python3
"""Translate the v5 table, lifted lookup and configuration with pinned native sources."""
import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import sys
import tomllib

HERE = Path(__file__).resolve().parent
RUST = HERE.parents[1] / "rust"
VERIFIER = HERE.parents[2] / "engine/upstream/crates/verifier/src"
sys.dont_write_bytecode = True
sys.path.insert(0, str(RUST))
from extract import check_backend, digest, output, require, run, verify_tools  # noqa: E402

# Keep line numbers, imports and declarations. Omitted lines become blank.
# Any change in the context, even outside an item, requires review.
SOURCES = {
    "lib.rs": ("afb0b89ef6f36c3a683048caaa6b83a18581d94f35fb26f6b8b47d47311c778f",
               [(8, 8), (16, 16), (21, 21), (31, 34), (57, 87), (125, 127)]),
    "layout.rs": ("7d18f57d8c88f39317cd07e4fcac988be2baeab9fcf88b25be32dbfef8581710",
                  [(100, 102)]),
    "whir.rs": ("bc1faf16288b4eaed8220c53b2af76bdf64cfeed74468183489703cdb2ad791f",
                [(1, 2), (5, 5), (8, 81)]),
}


def project():
    out = {}
    for name, (pin, ranges) in SOURCES.items():
        src = VERIFIER / name
        data = src.read_bytes()
        require(hashlib.sha256(data).hexdigest() == pin, f"Unreviewed source {name}")
        lines = data.splitlines(keepends=True)
        keep = {n for a, b in ranges for n in range(a, b + 1)}
        require(max(keep) <= len(lines), f"Short source {name}")
        projected = Path(name)
        projected.write_bytes(b"".join(
            line if n in keep else b"\n"
            for n, line in enumerate(lines[:max(keep)], start=1)))
        out[name] = {"full": pin, "retained": ranges, "projection": digest(projected)}
    return out


def lift_table_argument() -> None:
    """Aeneas cannot translate a global containing nested static references.

    Keep the complete lookup body. Bind its one global table read by a
    parameter of the same shared type that rustc promotes the table to.
    RustWhirConfig/FunsExternal.lean supplies the extracted initializer.
    This closure conversion is a review boundary.
    """
    path = Path("whir.rs")
    lines = path.read_bytes().splitlines(keepends=True)
    header = b"pub fn whir_queries(log_n: usize, log_inv_rate: usize"
    require(lines[50].startswith(header + b")"), "Unexpected lookup signature")
    array = lines[35].split(b": ")[1].split(b" =")[0]
    arg = b", WHIR_QUERIES: &'static " + array.replace(b"&[usize]", b"&'static [usize]")
    body = b"".join(lines[51:56])
    require(body.count(b"WHIR_QUERIES") == 1, "Expected one table reference")
    # Remove the table declaration and stop at the end of the lookup.
    # The other two passes use the original selected items, unmodified.
    lifted = lines[:56]
    lifted[34:41] = [b"\n"] * 7
    lifted[50] = lines[50].replace(header, header + arg)
    require(lifted[50].replace(arg, b"") == lines[50], "Parameter roundtrip")
    require(b"".join(lifted[51:]) == body, "Lookup body changed")
    path.write_bytes(b"".join(lifted))


def name_slices(raw: str) -> str:
    """Give each closed local slice a definition to avoid nested-let elaboration.

    Preserve every right-hand side and use exactly the original index order.
    This step is pinned to the reviewed Aeneas output and round-tripped.
    """
    intro, body = raw.split("  let s :=", 1)
    bindings, tail = ("  let s :=" + body).split("  Array.make 4#usize [", 1)
    start = intro.index("/-- [rust_whir_table::whir::WHIR_QUERIES]")
    names = re.findall(r"^  let (s[0-9]*) :=", bindings, re.M)
    require(names == ["s", *(f"s{i}" for i in range(1, 60))], "Unexpected slice sequence")
    require(re.findall(r"\bs[0-9]*\b", tail) == names, "Unexpected table order")
    for expr in re.split(r"^  let s[0-9]* :=", bindings, flags=re.M)[1:]:
        require(re.fullmatch(r"\s*Array\.to_slice\s*\(Array\.make \d#usize "
                             r"\[\s*\d+#usize(?:,\s*\d+#usize)*\s*\]\)\s*", expr),
                "Expected a closed slice of literal machine words")
    defs = re.sub(r"^  let (s[0-9]*) :=", r"def \1 : Slice Std.Usize :=", bindings, flags=re.M)
    back = re.sub(r"^def (s[0-9]*) : Slice Std.Usize :=", r"  let \1 :=", defs, flags=re.M)
    require(intro + back + "  Array.make 4#usize [" + tail == raw, "Table roundtrip")
    return (intro[:start] + "-- Closed slice bindings named by whir_config.py.\n" + defs + "\n"
            + intro[start:] + "  Array.make 4#usize [" + tail)


# Distinct crates preserve names in generated split-module imports.
PASSES = [
    ("rust_whir_table", "RustWhirTable", ["--start-from", "crate::whir::WHIR_QUERIES"]),
    ("rust_whir_lookup", "RustWhirLookup",
     ["--start-from", "crate::whir::whir_queries", "--include", "core::option"]),
    ("rust_whir_config", "RustWhirConfig",
     ["--start-from", "crate::whir::derive_config", "--opaque", "crate::whir::whir_queries"]),
]


def translate(root, profile, crate, namespace, options):
    path = root / crate
    path.mkdir()
    os.chdir(path)
    files = project()
    if namespace == "RustWhirLookup":
        lift_table_argument()
        files["whir.rs"]["lifted"] = digest("whir.rs")
    flags = profile["flags"]
    rust = ["--crate-type", "lib", "--crate-name", crate, "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    names = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(names) == ["layout.rs:", "lib.rs:", "whir.rs:"], str(names))
    charon = [*flags["charon"], *options]
    llbc = crate + ".llbc"
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(Path(llbc).read_text())["has_errors"], "Charon translation failed")
    lean = [a if a != "RustRoster" else namespace for a in flags["aeneas"]]
    if namespace != "RustWhirTable":
        lean.append("-split-files")
        lean.append("-all-computable")
    run("aeneas", *lean, "-dest", ".", llbc)
    original = {p.name: digest(p) for p in sorted(path.glob("*.lean"))}
    if namespace == "RustWhirTable":
        raw = Path(namespace + ".lean")
        (root / raw).write_text(name_slices(raw.read_text()))
    else:
        dest = root / namespace
        dest.mkdir()
        # Never import Aeneas's axiom templates. FunsExternal and TypesExternal
        # are hand-written modules audited with their generated callers.
        for name in ("Types.lean", "Funs.lean"):
            (dest / name).write_bytes(Path(name).read_bytes())
    return {"inputs": files, "rust": rust, "charon": charon, "aeneas": lean,
            "llbc": digest(llbc), "raw": original}


def check(work: Path, emit: bool) -> None:
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    generated = ["RustWhirTable.lean", "RustWhirLookup/Types.lean", "RustWhirLookup/Funs.lean",
                 "RustWhirConfig/Types.lean", "RustWhirConfig/Funs.lean"]
    bridges = ["RustWhirLookup/FunsExternal.lean", "RustWhirConfig/TypesExternal.lean",
               "RustWhirConfig/FunsExternal.lean"]
    evidence = {
        "scope": "Selected native WHIR items with lifted static parameter and named closed slices",
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "passes": {ns: translate(work, profile, crate, ns, opts) for crate, ns, opts in PASSES},
        "model": {p: digest(work / p) for p in generated},
        "reviewed_bridges": {p: digest(HERE / p) for p in bridges},
    }
    name = "whir_config.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in [*generated, name]:
            run("diff", "-u", HERE / p, work / p)
    print("Configuration evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
