"""Add the unchanged controller bodies to the symbolic wiring projection."""
from pathlib import Path
import sys
src, adjoint, output = map(Path, sys.argv[1:])
source = (src / "engine/src/gkr.rs").read_text()
def fragment(start, end):
    a = source.index(start)
    b = source.index(end, a)
    return source[a:b]
(output / "controller.rs").write_text(
    fragment("use crate::checked_eq::eq_table_checked;", "use fiat_shamir_prover::ProverState;") +
    fragment("fn opening(", "// In a zero-padded trace") +
    fragment("pub fn verify_scaled(", "#[cfg(test)]\nmod tests")
)
for name in ("reference.rs",):
    (output / name).write_bytes((adjoint / name).read_bytes())
base = (adjoint / "symbolic.rs").read_text()
(output / "full.rs").write_text(base[:base.index("fn main()")] +
    "mod controller_check;\nfn main(){controller_check::test();}\n")
