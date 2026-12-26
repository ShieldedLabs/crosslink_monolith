#!/usr/bin/env bash
# The production verifier and its checkout stay untouched.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mkdir -- "${1:?expected new absolute directory}"
dest=$(realpath "$1")
bash "$here/../fixtures/archive.sh" "$dest"
cd "$dest/pq-fat-pointer/engine"
patch --batch --fuzz=0 --no-backup-if-mismatch -p1 < "$here/record.patch"
cat "$here/../fixtures/vectors.rs" "$here/dump.rs" > src/flat/vectors.rs
printf '\npub mod vectors;\n' >> src/flat/mod.rs
cat > src/main.rs <<'RUST'
#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;
fn main() -> anyhow::Result<()> {
    crosslink_engine::flat::vectors::dump()
}
RUST
cargo build --locked --offline --release --target-dir "$dest/target" --bin crosslink-engine
cp "$dest/target/release/crosslink-engine" "$dest/dump"
