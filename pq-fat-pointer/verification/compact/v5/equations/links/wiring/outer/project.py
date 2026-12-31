from pathlib import Path
import sys
text = (Path(sys.argv[1]) / 'engine/src/flat/wiring.rs').read_text()

# Keep the extracted module name used by the checked Lean translation.
text = text.replace('crate::signature_trace::wots_digits', 'crosslink_lean::wots_digits')

def part(begin, end):
    i = text.index(begin)
    return text[i:text.index(end, i)]

# The concrete Evaluation sink overrides both defaults. The generic theorem
# takes these four methods as supplied operations, then specializes them.
Path('src.rs').write_text(
    '#![allow(dead_code,private_bounds,private_interfaces)]\n'
    + 'trait Wiring {\n    '
    + part('fn zero_suffix(&mut self, i: usize, first: usize)', ' {\n') + ';\n    '
    + part('fn fix_key(&mut self, i: usize, key: [u64; 4])', ' {\n') + ';\n    '
    + part('fn fix(&mut self, i: usize, j: usize, value: u64);', '#[cfg(test)]\nstruct Dense')
    + part('pub const CALLS:', 'pub const IO:')
    + (lambda s: s[s.index('pub struct Path {'):s.index('impl Sink for Vec<Path>')])((Path(sys.argv[1]) / 'engine/src/flat/v5/paths.rs').read_text())
    + part('struct Builder', '#[cfg(test)]\npub fn build')
    + 'pub fn root<W: Wiring>(b:&mut Builder<W>,p:&Path) { b.signature(p) }\n'
    + 'pub mod crosslink_lean {\n'
    + (lambda s: s[s.index('const BINOMIAL:'):s.index('pub fn wots(')])((Path(sys.argv[1])/'engine/src/signature_trace/wots.rs').read_text())
    + 'pub use digits as wots_digits;\n}\n'
)
