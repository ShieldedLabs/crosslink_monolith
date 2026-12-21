#!/usr/bin/env bash
# The production verifier and its checkout stay untouched.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
cd "$here/../../../engine"
sha256sum --quiet -c "$here/../engine.sha256"
mkdir -- "${1:?expected unused directory}"
dest=$(realpath "$1")
mkdir -p "$dest/engine/upstream"
cp -R .cargo Cargo.toml Cargo.lock src "$dest/engine/"
cp -R upstream/{Cargo.toml,Cargo.lock,crates,bench,scripts} "$dest/engine/upstream/"
for name in lean blincs native-blake3 statement; do
    ln -s "$PWD/../$name" "$dest/$name"
done
for name in proof-hash metal sme host-clmul; do
    ln -s "$PWD/$name" "$dest/engine/$name"
done
cd "$dest/engine"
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
