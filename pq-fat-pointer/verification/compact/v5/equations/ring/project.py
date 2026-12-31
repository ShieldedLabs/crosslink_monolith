"""Retain the source bodies used by standalone ring-switch verification."""
from pathlib import Path
import re
import sys

source = (Path(sys.argv[1]) / "engine/upstream/crates/verifier/src/ring_switch.rs").read_text()
base = """#![allow(dead_code)]
mod field;
use field::E;
const RING_MAP_WIDTH: usize = 8;
const K_BITS: usize = 64;
"""
names = ("frobenius_8", "ring_psi", "ring_horner", "ring_target",
         "ring_coefficients", "ring_weight", "ring_switch_with")
items = []
for name in names:
    prefix = "pub(crate) fn " if name == "ring_switch_with" else "fn "
    match = re.search(rf"^{re.escape(prefix)}{name}\([\s\S]*?^\}}", source, re.M)
    item = match.group()
    items.append(item if name == "ring_switch_with" else "pub " + item)
entry = """
pub fn ring_query(point: Vec<E>, s: &[E], challenges: &[E], query: &[E]) -> (E, E) {
    let (target, basis) = ring_switch_with(point, s, challenges);
    (target, basis(query))
}
"""
Path("src.rs").write_text(base + "\n" + "\n\n".join(items) + "\n" + entry)
