#!/usr/bin/env bash
# The native engine exposes its domain only inside the flat module. Compile
# the vector driver there in a disposable copy, leaving the real CLI intact.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mkdir -- "${1:?expected new absolute directory}"
dest=$(realpath "$1")
bash "$here/../fixtures/archive.sh" "$dest"
cd "$dest/pq-fat-pointer/engine"
cat "$here/../fixtures/vectors.rs" "$here/driver.rs" > src/flat/vectors.rs
printf '\npub mod vectors;\n' >> src/flat/mod.rs
cat > src/main.rs <<'RUST'
#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;
fn main() -> anyhow::Result<()> {
    crosslink_engine::flat::vectors::origins()
}
RUST
cargo build --locked --offline --release --target-dir "$dest/target" --bin crosslink-engine
cp "$dest/target/release/crosslink-engine" "$dest/origins"
