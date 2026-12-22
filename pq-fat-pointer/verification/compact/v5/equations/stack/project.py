"""Retain the deployed selector and sumcheck loop, with typed error tags."""
from pathlib import Path
import sys

top = Path(sys.argv[1]) / "engine"
project = Path(__file__).resolve().parent


def item(path, beginning):
    source = path.read_text()
    start = source.index(beginning)
    return source[start : source.index("\n}", start) + 2]


conv = item(top / "upstream/crates/prover/lean_vm_core/src/cpu/mod.rs", "pub fn from_scalar(")
loop = item(top / "src/flat/mod.rs", "fn read_sumcheck(")
assert loop.count("-> Result<Reduction>") == 1
loop = "pub " + loop.replace("-> Result<Reduction>", "-> Result<Reduction, SumcheckError>")
Path("src.rs").write_text((project / "prefix.rs").read_text() + "\n" + conv + "\n\n" +
                          (project / "errors.rs").read_text() + "\n" + loop + "\n")
