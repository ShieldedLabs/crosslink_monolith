from pathlib import Path
import sys

root = Path(sys.argv[1]) / "engine/src/flat"
links = (root / "links.rs").read_text()
wiring = (root / "wiring.rs").read_text()
head = "type LinkRound = (F, F, F);"
entry = "pub(super) fn verify_dot("
checked = "crate::checked_eq::eq_table_checked(&low)"
if wiring.count("pub const IO: usize = 18;\npub type Row = [F; IO];") != 1:
    raise ValueError("Unexpected width")
if links.count(head) != 1 or links.count(entry) != 1 or links.count(checked) != 1:
    raise ValueError("Ambiguous projection boundary")
body = links[links.index(head):links.index("\n}", links.index(entry)) + 2]
body = body.replace(entry, "pub fn verify_dot(").replace(checked, "eq_table_checked(&low)")
header = Path(__file__).with_name('prelude.rs').read_text()
Path("src.rs").write_text(header + body + "\n")
