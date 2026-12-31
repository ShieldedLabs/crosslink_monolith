#!/usr/bin/env python3
"""Regenerate the checked standalone WHIR controller, folding, batching, reads, columns, points, typed claims and final checks."""
import argparse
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

# The host implementation is pinned for review, not translated by this script.
# Each algorithm module is used byte for byte. Only the tiny root changes.
PINS = {
    "whir.rs": "9a2a1e068ae560c7e8a02f6f2f998caabeaee0fc2e865edc25487f4599deb90e",
    "whir/checked.rs": "f6abbf51af963ad309da043181be50c0ff55d94b459d2f15d4c9a8e8b615e548",
    "whir/checked_host.rs": "a640a29492ef905fa9d2fe2686d8933b20e476d8c0d67939f63df3ea2eb8f815",
    "whir/checked_claims.rs": "78b3b9414ae4295e50f97a4a2d013dcede166b004ff28316d01cd884187f1d47",
    "whir/checked_vectors.rs": "f3b681fafeec079f9ff5cc0ff27de5178eda97f555edf3272cba5695c6ad82a0",
    "whir/checked_domain.rs": "4e309a0500e5e14d450ebb5ddef4d4e2035978d22352f453229e32ab1b075107",
    "whir/checked_reads.rs": "501de553fead097c39a553e4e2a0f9b41cb897bb3d76e94dc57505bcaddbd41d",
    "transcript.rs": "21868fbef3e48ba2a8e8f742e4fe993b4088e4292dcb95facc91fca078ae4809",
    "whir/checked_fold.rs": "20b4db699d7ccaef2f3f7fec46d4bfcd67b9b1f8c63d8af41bb14575ac36e3f5",
    "whir/checked_rows.rs": "bb94b649e4a01ddd173ef23d010fbc693d77f11909134e6e38ad93b289e728a1",
    "field.rs": "bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6",
}


# Signature-only declarations used to type-check calls in checked_reads.rs.
# The actual transcript is pinned above and extracted separately by nonce.py.
# FunsExternal links each method to that extraction, including the returned
# state on errors. Charon excludes all three stub bodies.
READ_ROOT = """\
mod field;
mod transcript;
pub use transcript::VerifierError;
mod checked_reads;
"""
READ_DECLARATIONS = """\
// Type-checking declarations only. Neither body nor layout is translated.
use crate::field::E;
pub struct Transcript;
pub struct VerifierError;
impl Transcript {
    pub fn next_scalar(&mut self) -> Result<E, VerifierError> { unreachable!() }
    pub fn next_scalars(&mut self, _n: usize) -> Result<Vec<E>, VerifierError> { unreachable!() }
    pub fn sample(&mut self) -> E { unreachable!() }
}
"""


def translate(root, profile, module, namespace):
    crate = "rust_" + module
    directory = root / crate
    directory.mkdir()
    os.chdir(directory)
    name = module + ".rs"
    Path(name).write_bytes((VERIFIER / "whir" / name).read_bytes())
    sources = ["lib.rs", name]
    flags = profile["flags"]
    charon = [*flags["charon"], "--start-from", "crate::" + module]
    if module == "checked":
        # The only item imported from super is the original grinding bit count.
        line = (VERIFIER / "whir.rs").read_bytes().splitlines(keepends=True)[24]
        require(line == b"pub const QUERY_GRINDING_BITS: u32 = 17;\n", "Grinding constant drift")
        Path("lib.rs").write_bytes(line + b"mod checked;\n")
    else:
        # checked_domain includes the complete portable field call graph.
        # The other modules use bridges to their separate field extraction.
        Path("field.rs").write_bytes((VERIFIER / "field.rs").read_bytes())
        Path("lib.rs").write_text(f"mod field;\nmod {module};\n")
        sources.append("field.rs")
        if module != "checked_domain":
            charon += ["--opaque", "crate::field"]
        if module == "checked_fold":
            # Expose the actual u64 newtype for native .0 accesses.
            charon += ["--include", "crate::field::K"]
        elif module == "checked_reads":
            Path("lib.rs").write_text(READ_ROOT)
            Path("transcript.rs").write_text(READ_DECLARATIONS)
            sources.append("transcript.rs")
            charon += ["--include", "crate::field::E", "--opaque", "crate::transcript"]
        elif module == "checked_claims":
            # Keep the exact dependency signatures and exclude only the
            # implementations already translated in independent passes.
            Path("lib.rs").write_text(
                "mod field;\nmod checked_domain;\nmod checked_vectors;\nmod checked_claims;\n"
            )
            for dependency in ("checked_domain", "checked_vectors"):
                path = dependency + ".rs"
                Path(path).write_bytes((VERIFIER / "whir" / path).read_bytes())
                sources.append(path)
                charon += ["--opaque", "crate::" + dependency]
    rust = ["--crate-type", "lib", "--crate-name", crate, "--edition", "2024",
            "--target", profile["target"]["triple"], *flags["rustc"], "lib.rs"]
    names = output("rustc", *rust, "--emit=dep-info=-").splitlines()
    require(sorted(names) == sorted(x + ":" for x in sources), str(names))
    llbc = crate + ".llbc"
    run("charon", "rustc", *charon, "--dest-file", llbc, "--", *rust)
    require(not json.loads(Path(llbc).read_text())["has_errors"], "Charon translation failed")
    lean = [namespace if s == "RustRoster" else s for s in flags["aeneas"]]
    lean += ["-split-files", "-all-computable"]
    run("aeneas", *lean, "-dest", ".", llbc)
    original = {p.name: digest(p) for p in sorted(directory.glob("*.lean"))}
    expected = {"Types.lean", "Funs.lean"}
    if module == "checked_domain":
        # The only omitted builtin is u64::reverse_bits from RustField.
        expected.add("FunsExternal_Template.lean")
    elif module != "checked":
        expected |= {"TypesExternal_Template.lean", "FunsExternal_Template.lean"}
    require(set(original) == expected, "Unexpected generated files")
    dest = root / namespace
    dest.mkdir()
    # The templates contain axioms and never become Lean inputs.
    for name in ("Types.lean", "Funs.lean"):
        (dest / name).write_bytes(Path(name).read_bytes())
    return {"inputs": {s: digest(s) for s in sources}, "rust": rust, "charon": charon,
            "aeneas": lean, "llbc": digest(llbc), "raw": original}


def check(work, emit):
    require(work.is_absolute(), "Use a new absolute directory")
    work.mkdir()
    os.chdir(RUST)
    profile = tomllib.loads(Path("extraction.toml").read_text())
    for key in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    verify_tools(profile, work, False)
    check_backend(profile["pins"])
    for path, pin in PINS.items():
        require(digest(VERIFIER / path) == pin, f"Unreviewed source {path}")
    # Flat and checked WHIR are separate crates. Keep the fully typed
    # equality helper byte-identical, apart from the visibility modifier.
    flat = (HERE.parents[2] / "engine/src/flat/mod.rs").read_bytes()
    vectors = (VERIFIER / "whir/checked_vectors.rs").read_bytes()
    item = rb"(fn claim_eq\([\s\S]*?^\})"
    shared = re.findall(rb"^" + item, flat, re.M)
    checked = re.findall(rb"^pub\(super\) " + item, vectors, re.M)
    require(len(shared) == 1 and shared == checked, "Flat and checked claim_eq differ")
    stages = [("checked", "RustChecked"), ("checked_rows", "RustCheckedRows"),
              ("checked_fold", "RustCheckedFold"), ("checked_reads", "RustCheckedReads"),
              ("checked_domain", "RustCheckedDomain"), ("checked_vectors", "RustCheckedVectors"),
              ("checked_claims", "RustCheckedClaims")]
    models = [f"{ns}/{kind}.lean" for _, ns in stages for kind in ("Types", "Funs")]
    links = [f"{ns}/{kind}External.lean" for _, ns in stages[1:]
             for kind in ("Types", "Funs") if (ns, kind) != ("RustCheckedDomain", "Types")]
    evidence = {
        "scope": "Checked standalone WHIR generic controller, query weights, row folds, batch, quadratic reads, query sampling, domain weights, point assembly, typed claims and residual checks",
        "sources": PINS,
        "projector_sha256": digest(__file__),
        "profile_sha256": digest(RUST / "extraction.toml"),
        "passes": {ns: translate(work, profile, m, ns) for m, ns in stages},
        "model": {p: digest(work / p) for p in models},
        "reviewed_bridges": {p: digest(HERE / p) for p in links},
    }
    name = "whir_checked.json"
    (work / name).write_text(json.dumps(evidence, sort_keys=True, indent=2) + "\n")
    if not emit:
        for p in [*models, name]:
            run("diff", "-u", HERE / p, work / p)
    print("Checked driver evidence SHA-256", digest(work / name))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    parser.add_argument("--emit", action="store_true", help="emit to scratch only for review")
    args = parser.parse_args()
    check(args.destination, args.emit)
