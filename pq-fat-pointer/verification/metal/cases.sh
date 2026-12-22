#!/usr/bin/env bash
# Exercise the Rust projection and standard keyed BLAKE3 on CPU.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../..")
work=$(realpath -e "${1:?expected an existing check directory}")
mkdir "$work/rust"
cd "$work/rust"
mkdir -p src examples
cp "$root/engine/metal"/{Cargo.lock,Cargo.toml} .
# Keep the original locked dependencies. No shader compilation or GPU access.
printf '//! Test harness only.\n' > src/lib.rs
cat "$here/launch.rs" "$here/cases.rs" > examples/chain_cases.rs
python3 -B - "$root/engine/metal/src/lib.rs" "$here/trace.rs" <<'PYTHON'
from pathlib import Path
import sys

source, template = map(Path, sys.argv[1:])
host = source.read_text().splitlines(keepends=True)
text = template.read_text()
for marker, start, end in (("DISPATCH", 214, 256), ("DRAIN", 284, 289), ("LEAF", 341, 356), ("PARENT", 392, 393)):
    slot = "// INSERT_" + marker
    if text.count(slot) != 1:
        raise ValueError(f"Missing or duplicated {marker} slot")
    text = text.replace(slot, "".join(host[start - 1:end]))
text = text.replace("crate::checked::", "")
Path("examples/trace.rs").write_text(text)
PYTHON
export CARGO_BUILD_JOBS=4
cargo run --locked --offline --release --example chain_cases > "$work/rust.tsv"
test "$(wc -l < "$work/rust.tsv")" -eq 303
