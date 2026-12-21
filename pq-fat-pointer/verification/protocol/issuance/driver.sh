#!/usr/bin/env bash
# The native engine exposes its domain only inside the flat module. Compile
# the vector driver there in a disposable copy, leaving the real CLI intact.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
cd "$here/../../../engine"
sha256sum --quiet -c "$here/../engine.sha256"
mkdir -- "${1:?expected new absolute directory}"
dest=$(realpath "$1")
mkdir "$dest/engine"
cp -R .cargo Cargo.toml Cargo.lock src "$dest/engine/"
for name in lean blincs native-blake3 statement; do
    ln -s "$PWD/../$name" "$dest/$name"
done
for name in upstream proof-hash metal sme host-clmul; do
    ln -s "$PWD/$name" "$dest/engine/$name"
done
cd "$dest/engine"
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
