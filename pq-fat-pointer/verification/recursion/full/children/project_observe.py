#!/usr/bin/env python3
"""Re-extract child observation, digest, cache, and nonce controllers."""
import os
from pathlib import Path
import runpy
import sys
import tomllib

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
replace_once = runpy.run_path(str(HERE / "project_quorum.py"))["replace_once"]


def project(source: str) -> str:
    first = source.index("    fn observe(")
    after = source.index("    pub fn scalar(", first)
    observe = source[first:after]
    first = source.index("    pub fn digest(")
    after = source.index("    pub fn sample(", first)
    digest = source[first:after]
    first = source.index("    pub fn grind(")
    after = source.index("    pub fn queries(", first)
    grind = source[first:after]

    # Read holds already decoded little-endian limbs. Erase the read-only
    # borrow of the input tape and preserve the absent-tape distinction.
    observe = replace_once(observe, "self.raw {", "self.raw.as_ref() {")
    observe = replace_once(observe, "from_scalar(x).to_limbs()", "x")
    # The pinned backend lacks models for the two iterator helpers used
    # here. The loop stops at the same first nonzero suffix word, and
    # allocation still evaluates positions 0, 1, and 2 in that order.
    observe = replace_once(observe, "self.valid &= val[width..].iter().all(|&w| w == 0);",
                           """let suffix = &val[width..];
                let mut clean = true;
                let mut i = 0;
                while clean && i < suffix.len() {
                    clean = suffix[i] == 0;
                    i += 1;
                }
                self.valid &= clean;""")
    observe = replace_once(observe, "let [x, y, z] = std::array::from_fn(|i| {",
                           "let choose = |i: usize| {")
    observe = replace_once(observe, "        });\n        self.pending.push",
                           "        };\n        let [x,y,z] = [choose(0),choose(1),choose(2)];\n        self.pending.push")
    # Narrow wire addition is XOR. Expand the lazy option match because
    # the translation of its mutable-capture closure cannot return both
    # the result and the updated Reader.
    digest = replace_once(digest, "[a + d, b + d, c]", "[ops::xor(a,d), ops::xor(b,d), c]")
    digest = replace_once(digest,
                          "        self.ground\n            .take()\n            .unwrap_or_else(|| self.squeeze_challenge().0)",
                          """        match self.ground.take() {
            Some(x) => x,
            None => self.squeeze_challenge().0,
        }""")
    grind = replace_once(grind, "d.bits::<64>()", "ops::bits64(d)")
    grind = replace_once(grind,
                         "self.b\n            .pack(&bits[..verifier::QUERY_GRINDING_BITS as usize])\n            .is_zero();",
                         "ops::is_zero(self.b.pack(&bits[..verifier::QUERY_GRINDING_BITS as usize]));")

    # All remaining words use the same parent builder. The omitted
    # opening-level field is unchanged by every method in this projection.
    methods = (observe + digest + grind).replace("W<'a>", "u64").replace("H<'a>", "H")
    return """mod ops;
use ops::{Builder,verifier};

type H = [u64; 4];

struct Read { scalars: Vec<[u64;3]> }

struct Reader {
    b: Builder,
    raw: Option<Read>,
    pos: usize,
    valid: bool,
    cv: H,
    pending: Vec<H>,
    ground: Option<[u64;3]>,
    bound: usize,
}

impl Reader {
    fn squeeze(&mut self) -> H { unimplemented!() }

""" + methods.rstrip() + "\n}\n"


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
    constant = "pub const QUERY_GRINDING_BITS: u32 = 17;"
    verifier = (root / "engine/upstream/crates/verifier/src/whir.rs").read_text()
    if verifier.count(constant) != 1:
        raise ValueError("The native query-grinding width no longer matches the checked circuit")
    Path("ops.rs").write_bytes((HERE / "observe_ops.rs").read_bytes())
    flags = profile["flags"]
    tools["run"](
        "charon", "rustc", *flags["charon"], "--start-from", "crate::_::digest",
        "--start-from", "crate::_::challenge", "--start-from", "crate::_::grind",
        "--opaque", "crate::ops", "--opaque", "crate::_::squeeze", "--dest-file", "observe.llbc",
        "--", "--crate-type", "lib", "--crate-name", "rust_full_observe", "--edition", "2024",
        "--target", profile["target"]["triple"], *flags["rustc"], "src.rs",
    )
    tools["run"](
        "aeneas", "-backend", "lean", "-namespace", "RustFullObserve", "-loops-to-rec",
        "-warnings-as-errors", "-abort-on-error", "-no-progress-bar", "-split-files",
        "-dest", "generated", "observe.llbc",
    )
    funs = work / "generated/Funs.lean"
    funs.write_text(replace_once(funs.read_text(), "namespace RustFullObserve\n",
                                 "namespace RustFullObserve\nvariable [RustFullReader.BlockHash]\n"))
    for name in ("Types.lean", "Funs.lean"):
        tools["run"]("cmp", HERE / "Observe" / name, work / "generated" / name)
    print("The recursive observation and nonce projections match checked Lean.", flush=True)


if __name__ == "__main__":
    for variable in ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_TARGET"):
        os.environ.pop(variable, None)
    extract(*(Path(arg).resolve() for arg in sys.argv[1:]))
