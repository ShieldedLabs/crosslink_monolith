"""Project the coefficient loop called by the packed BLAKE3 verifier."""
from pathlib import Path
import sys

source = (Path(sys.argv[1]) / "engine/src/flat/packing.rs").read_text()
start = source.index("fn packed_coefficients(")
end = source.index("\n}", start) + 2
boilerplate = "#![allow(dead_code)]\nmod ops;\nuse ops::F192 as F;\n\n"
Path("src.rs").write_text(boilerplate + "pub " + source[start:end] + "\n")
