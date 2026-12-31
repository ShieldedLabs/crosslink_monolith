"""Retain the production batching and basis equality bodies for extraction."""
from pathlib import Path
import re
import sys

source = (Path(sys.argv[1]) / "engine/src/flat/mod.rs").read_text()
items = []
for name in ("batch_slice<T>", "claim_eq"):
    item = re.search(rf"^fn {re.escape(name)}\([\s\S]*?^\}}", source, re.M)
    if item is None:
        raise ValueError(f"Missing production helper {name}")
    items.append("pub " + item.group())
Path("src.rs").write_text(
    "#![allow(dead_code)]\nmod field;\nuse field::E;\n\n" + "\n\n".join(items) + "\n"
)
