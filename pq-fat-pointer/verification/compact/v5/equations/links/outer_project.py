"""Project the flat link verifier entry from the pinned Rust candidate."""
from pathlib import Path
import sys

flat = Path(sys.argv[1]) / "engine/src/flat"
links = (flat / "links.rs").read_text()
wiring = (flat / "wiring.rs").read_text()
layout = (flat / "mod.rs").read_text()


def unique(source, marker):
    if source.count(marker) != 1:
        raise ValueError(f"Missing or ambiguous source section {marker!r}")
    return source.index(marker)


def item(source, marker):
    start = unique(source, marker)
    return source[start:source.index("\n}", start) + 2] + "\n"


unique(wiring, "pub const IO: usize = 18;\npub type Row = [F; IO];")
unique(wiring, "pub use super::v5::paths::Path;")
unique(wiring, """pub(super) fn evaluate_with(
    paths: &[Path],
    random: &[F],
    point: &[F],
    columns: &Row,
    key: [u64; 4],
    table: impl Fn(&[F]) -> Vec<F>,
) -> Result<(F, Row)> {""")
unique(links, """pub(super) fn verify_dot(
    t: &mut Transcript<'_>,
    log: usize,
    evaluate: impl FnOnce(&[F]) -> Result<(F, Row)>,
) -> Result<(Vec<F>, F)> {""")
unique(layout, """fn samples(t: &mut Transcript<'_>, n: usize) -> Vec<F> {
    t.samples(n).into_iter().map(from_scalar).collect()
}""")
unique(layout, "links::verify(t, self)")
instance = item(layout, "struct Instance {")
body = item(links, "pub fn verify(")
table = "crate::checked_eq::eq_table_checked"
unique(body, table)
# This pinned Aeneas version rejects the bare higher-ranked function item.
# No change to arguments, return value, call order or captured context.
body = body.replace(table, f"|ys| {table}(ys)")
prelude = Path(__file__).with_name("outer_prelude.rs").read_text()
# The external log operation uses RustLayout's separately extracted getter.
layout_link = "impl Instance { fn log(&self) -> usize { ops::log(self) } }\n"
Path("src.rs").write_text(prelude + instance + layout_link + body)
