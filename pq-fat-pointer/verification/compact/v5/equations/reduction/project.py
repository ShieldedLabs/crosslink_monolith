from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
native = root / 'native-blake3/src'
circuit = (native / 'circuit.rs').read_text()
sumcheck = (native / 'sumcheck.rs').read_text()

def constant(name):
    pattern = rf'^(?:pub(?:\(crate\))? )?const {name}: usize = [^;]+;'
    return re.search(pattern, circuit, re.M).group(0)

start = sumcheck.index('fn reduction_weights(')
end = sumcheck.index('    pub fn finish(', start)
block = sumcheck[start:end] + '}\n'
prefix = '''#![allow(dead_code)]
mod ops;
use ops::F192 as F;
'''
prefix += '\n'.join(constant(name) for name in ('ADDS', 'TRIPLES')) + '\n'
prefix += '''#[derive(Clone, Copy)]
pub struct RoundError;
type Result<T> = std::result::Result<T, RoundError>;
macro_rules! ensure {
    ($condition:expr, $message:literal) => {
        if !$condition { return Err(RoundError); }
    };
}
'''
suffix = '''
pub fn reduce_new(rho: F, selector: Vec<F>) -> Reduction {
    Reduction::new(rho, selector)
}

pub fn reduce_round(r: &mut Reduction, coeff: [F; 3], t: F) -> Result<()> {
    r.round(coeff, t)
}
'''
Path('src.rs').write_text(prefix + block + suffix)
