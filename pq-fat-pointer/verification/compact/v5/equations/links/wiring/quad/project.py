from pathlib import Path
import sys
text = (Path(sys.argv[1]) / 'engine/src/flat/wiring.rs').read_text()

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
    + part('struct Builder', '    fn path(')
    + part('    fn quad(', '    fn chains(')
    + '}\n\npub fn root<W: Wiring>(b:&mut Builder<W>,nodes:&mut [Option<usize>],base:u64,shift:u32)->usize{ b.quad(nodes,base,shift) }\n'
)
