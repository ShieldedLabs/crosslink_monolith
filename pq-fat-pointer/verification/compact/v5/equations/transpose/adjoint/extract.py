"""Project unchanged Rust bodies into the symbolic-expression test harness."""
from pathlib import Path
import sys

src, out = map(Path, sys.argv[1:])
def part(file, start, end):
    text = (src / file).read_text()
    a = text.index(start)
    b = text.index(end, a)
    return text[a:b]

circuit = "native-blake3/src/circuit.rs"
sums = "native-blake3/src/sumcheck.rs"
engine = "native-blake3/src/engine.rs"
gkr = "engine/src/gkr.rs"
(out / "circuit.rs").write_text(
    "use super::F192;\n"
    + part(circuit, "const IV:", "struct Trace")
    + part(circuit, "/// Additive coordinates", "#[cfg(test)]\nmod tests")
    + "\ninclude!(\"reference.rs\");\n"
)
(out / "body.rs").write_text(
    part(sums, "fn reduction_weights(", "    pub fn round(") + "}\n"
    + "mod native_blake3 { use crate::circuit; pub mod engine { use crate::F;"
    + "pub use crate::circuit::{Triple,transpose_with_xof};"
    + part(engine, "pub fn transpose(", "pub const FOLDED:")
    + "}}\nuse native_blake3::engine::transpose;\n"
    + part(gkr, "const GATE_LOG:", "// Sum over all lanes")
    + part(gkr, "fn xof_weights(", "fn opening(")
)

# Pin the producer call site as well as the wiring wrapper used by the probe.
prover = part(gkr, "pub(super) fn prove_outputs(", "pub fn verify_scaled(")
assert "let (linear, _) = wiring(r, &gates, &mem, ps.sample(), upper.is_some());" in prover
assert "wiring_with" not in prover and "eq_table_checked" not in prover
(out / "gkr_prover.rs").write_text(prover)
