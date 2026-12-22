"""Project both digest selections from the flat signature builder."""
from pathlib import Path
import sys
wiring=(Path(sys.argv[1])/'engine/src/flat/wiring.rs').read_text()
signature=wiring[wiring.index('    fn signature('):]
def take(a,b):
    start=signature.index(a)
    return signature[start:signature.index(b,start)]
Path('src.rs').write_text("""pub struct Path { pub digest: [u64; 4] }
pub fn tree(p: &Path) -> u64 {
""" + take('        let ht =','        let mut roots') + """        ht
}
pub fn leaf(p: &Path, t: usize) -> u64 {
""" + take('            let pos =','            let at =')+"""            index
}
""")
