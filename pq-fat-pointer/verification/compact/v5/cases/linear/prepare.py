"""Compile unmodified extraction with one additional, kernel-checked csimp import."""
from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys


def require(value, reason):
    if not value:
        raise SystemExit(reason)


def add_once(data, before, extra):
    require(data.count(before) == 1, "unexpected generated module initialization")
    return data.replace(before, before + extra)


def check_c(stock, emitted):
    # Construct an expectation in memory only. Never edit or link rewritten C.
    header = b"// Imports: public import Init public meta import Init public import Aeneas"
    expected = add_once(stock, header, b" import LinearSlice")
    old = b"lp_aeneas_Aeneas_Std_core_slice_Slice_split__at___redArg"
    new = b"l_Compact_LinearSlice_splitAt___redArg"
    require(stock.count(old) == 11 and stock.count(b"= " + old + b"(") == 10,
            "review immutable split_at call sites after an extraction or compiler update")
    expected = expected.replace(old, new)
    for prefix in (b"runtime_", b""):
        init = prefix + b"initialize_aeneas_Aeneas"
        for block in (
            b"lean_object* " + init + b"(uint8_t builtin);\n",
            b"res = " + init + b"(builtin);\n"
            b"if (lean_io_result_is_error(res)) return res;\nlean_dec_ref(res);\n",
        ):
            expected = add_once(expected, block, block.replace(b"aeneas_Aeneas", b"LinearSlice"))
    require(expected == emitted, "unexpected changes outside the split_at calls and new import")
    print("Checked the proved replacement at all 10 immutable split_at calls.")
    print("Stock C SHA-256", sha256(stock).hexdigest())
    print("Diagnostic C SHA-256", sha256(emitted).hexdigest())


def module(name, *, meta=False, public=True):
    return dict(module=name, isMeta=meta, isExported=public, importAll=False)


def artifacts(*extensions):
    return [str(Path("LinearSlice." + ext).resolve(strict=True)) for ext in extensions]


def prepare(project, lean):
    ir = project / ".lake/build/ir"
    source = project / "RustRoster.lean"
    require(Path("RustRoster.lean").read_bytes() == source.read_bytes(), "extraction drift")
    setup = json.loads((ir / "RustRoster.setup.json").read_text())
    require(setup["name"] == "RustRoster" and setup["package"] == "FatPointer" and
            setup["isModule"] and setup.get("imports") is None, "unexpected stock setup")
    # Preserve the direct imports recorded by the stock compiler. Appending
    # this private module registers its csimp before the actual Rust call sites.
    setup["imports"] = [
        module("Init"), module("Init", meta=True), module("Aeneas"),
        module("LinearSlice", public=False),
    ]
    setup["importArts"]["LinearSlice"] = [
        artifacts("olean", "olean.server"), artifacts("ir.sig", "ir"),
    ]
    Path("RustRoster.setup.json").write_text(json.dumps(setup, indent=2) + "\n")
    subprocess.run([lean, "-j1", "--setup=RustRoster.setup.json", "-o", "RustRoster.olean",
                    "-c", "RustRoster.c", "RustRoster.lean"], check=True)
    require(Path("RustRoster.lean").read_bytes() == source.read_bytes(), "source changed")
    check_c((ir / "RustRoster.c").read_bytes(), Path("RustRoster.c").read_bytes())


if __name__ == "__main__":
    prepare(Path(sys.argv[1]), sys.argv[2])
