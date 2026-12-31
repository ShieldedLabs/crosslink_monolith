from pathlib import Path
import sys
text = (Path(sys.argv[1]) / "engine/src/flat/wiring.rs").read_text()
def part(start,stop):
    i = text.index(start)
    return text[i:text.index(stop,i)]
Path("src.rs").write_text(
"""#![allow(dead_code)]
mod ops;
use ops::{F192 as F, F192Unreduced, F64};
"""
+part("pub const CALLS","pub use super::v5::paths::Path;")
+part("trait Wiring","#[cfg(test)]\nstruct Dense")
+part("struct Destinations","// The first five groups")
+part("struct Evaluation","struct Builder")
+"""
fn apply_fix(e:&mut Evaluation<'_>,i:usize,j:usize,value:u64){ e.fix(i,j,value); }
fn apply_copy(e:&mut Evaluation<'_>,i:usize,j:usize,s:usize,n:usize){ e.copy(i,j,s,n); }
fn apply_key(e:&mut Evaluation<'_>,i:usize,key:[u64;4]){e.fix_key(i,key);}
fn apply_zero(e:&mut Evaluation<'_>,i:usize,j:usize){e.zero_suffix(i,j);}
""")
