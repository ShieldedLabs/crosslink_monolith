"""Copy the verifier-only item fragments without translating the bodies."""
from pathlib import Path
import sys
src = Path(sys.argv[1])
w = (src / "engine/src/flat/wiring.rs").read_text()
d = (src / "engine/src/signature_trace/wots.rs").read_text()
p = (src / "engine/src/flat/v5/paths.rs").read_text()

# Keep the extracted module name used by the checked Lean translation.
w = w.replace('crate::signature_trace::wots_digits', 'crosslink_lean::wots_digits')

def part(text, start, end):
    a = text.index(start)
    return text[a:text.index(end,a)]

Path("src/projection.rs").write_text(
    part(w, "pub const CALLS", "pub use super::v5::paths::Path;")
    + part(p, "#[derive(Clone, Copy)]\npub struct Path", "impl Sink for Vec<Path>")
    + "mod crosslink_lean {\n"
    + part(d, "const BINOMIAL:", "pub fn wots(")
    + "pub use digits as wots_digits;\n}\n"
    + part(w, "trait Wiring", "#[cfg(test)]\nstruct Dense")
    + part(w, "struct Destinations", "// The first five groups")
    + part(w, "struct Evaluation", "#[cfg(test)]\npub fn build")
    + part(w, "struct Weights", "#[cfg(test)]\nmod tests")
)
