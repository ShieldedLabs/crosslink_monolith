"""Read the complete verifier-only equality table implementation."""
from pathlib import Path
import sys

source = (Path(sys.argv[1]) / "engine/src/checked_eq.rs").read_text()
prefix = "use primitives::field::F192;\n"
if not source.startswith(prefix):
    raise ValueError("Unexpected checked_eq.rs imports")
source = source[len(prefix):].replace("pub(crate) fn eq_table_checked", "pub fn eq_table_checked")
Path("src.rs").write_text("#![allow(dead_code)]\nmod ops;\nuse ops::F192;\n" + source)
