"""Use the unmodified controller bodies inside a local Rust module."""
from pathlib import Path
import sys
flat = Path(sys.argv[1]) / "engine/src/flat"
def body(file, prefix):
    text = (flat / file).read_text()
    a = text.index(prefix)
    return text[a:text.index("\n}", a)+2] + "\n"
Path("projection.rs").write_text(
    next(line for line in (flat / "packing.rs").read_text().splitlines(keepends=True)
         if line.startswith("use crate::checked_eq::eq_table_checked;"))
    + body("mod.rs", "fn samples(")
    + body("links.rs", "fn dot(")
    + body("links.rs", "pub fn verify(")
    + body("links.rs", "pub(super) fn verify_dot(")
    + body("packing.rs", "fn packed_dot<")
    + body("packing.rs", "pub(super) fn verify_points(")
)
