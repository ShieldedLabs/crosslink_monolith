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
    + '    fn chains(&mut self, digits: [u8; 64], base: u64) -> [Option<usize>; 64] {\n'
    + ''.join('    '+line for line in part('        let mut heads = [None; 64];', '\n        heads\n    }').splitlines(True)) + '\n'
    + '            heads\n    }\n}\n\npub fn root<W: Wiring>(b:&mut Builder<W>,digits:[u8;64],base:u64)->[Option<usize>;64]{ b.chains(digits,base) }\n'
)
# Pin the surrounding controller too. Only the two chain loops and Builder.call
# are projected to the extraction above.
Path('signature.fragment').write_text(part('    fn signature(', '\n}\n\n#[cfg(test)]\npub fn build'))
