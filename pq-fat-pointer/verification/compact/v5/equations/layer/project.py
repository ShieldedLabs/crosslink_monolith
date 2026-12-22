"""Project the native read_layer loop and the exact limb conversion."""
from pathlib import Path
import sys

root = Path(sys.argv[1]) / "engine"
cpu = (root / "upstream/crates/prover/lean_vm_core/src/cpu/mod.rs").read_text()
gkr = (root / "src/gkr.rs").read_text()


def item(source, beginning):
    start = source.index(beginning)
    return source[start : source.index("\n}", start) + 2]


conversion = item(cpu, "pub fn from_scalar(")
read_layer = item(gkr, "pub(super) fn read_layer(").replace("pub(super)", "pub", 1)
prologue = """#![allow(dead_code)]
mod ops;
use ops::{F192, Transcript, VerifierError};
use ops as verifier;
type F = F192;"""
Path("src.rs").write_text(f"{prologue}\n\n{conversion}\n\n{read_layer}\n")
