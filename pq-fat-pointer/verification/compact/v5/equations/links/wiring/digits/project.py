"""Preserve the complete WOTS decoder and the builder's message-pair expression."""
from pathlib import Path
import sys
source=Path(sys.argv[1])
text=(source / 'engine/src/signature_trace/wots.rs').read_text()
wiring=(source / 'engine/src/flat/wiring.rs').read_text()
start=wiring.index('            let digits = crate::signature_trace::wots_digits(')
expression=wiring[start:wiring.index('\n',start)].replace('crate::signature_trace::', 'crosslink_lean::')
Path("src.rs").write_text(text[text.index("const BINOMIAL:"):text.index("pub fn wots(")]
    + "mod crosslink_lean { pub use super::digits as wots_digits; }\n"
    + "pub fn pair(a: u64, b: u64) -> [u8; 64] {\n" + expression + "\n            digits\n}\n")
