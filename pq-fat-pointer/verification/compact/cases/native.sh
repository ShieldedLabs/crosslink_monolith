#!/usr/bin/env bash
# Build a native differential oracle in an isolated, revision-pinned engine.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
compact=$(realpath "$here/..")
root=$(realpath "$here/../../..")
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash native.sh NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
python3 "$compact/translate.py" "$work/extracted"
snapshot=3625da72f271d083aa57d02a6817d32bf0512ee9
mkdir "$work/source"
git -C "$root/.." archive --format=tar "$snapshot" -- \
    pq-fat-pointer/{engine,statement,lean,blincs,native-blake3} crosslink_zkp_epoch/src/blincs.rs |
    tar -xf - -C "$work/source"
cd "$work/source/pq-fat-pointer/engine"
if [[ -d "$root/engine/upstream/.git" ]]; then
    export LEANVM_SOURCE="$root/engine/upstream"
fi
bash setup.sh
(cd upstream && sha256sum --quiet -c "$root/verification/recursion/upstream.sha256")
patch -p1 --fuzz=0 < "$root/verification/protocol/public-access/record.patch"
# The driver source is the same single file passed to Charon. Use the
# pinned compiler for extraction, and the standard engine compiler here.
mkdir -p driver/src src/bin
cp "$work/extracted/src/lib.rs" driver/src/
cat > driver/Cargo.toml <<'TOML'
[package]
name = "rust-roster"
version = "0.1.0"
edition = "2024"
publish = false
TOML
sed -i '/^\[dependencies\]$/a rust-roster = { path = "driver" }\nblake3 = "=1.8.9"' Cargo.toml
cp "$here/native.rs" src/flat/compact.rs
printf '\npub mod compact;\n' >> src/flat/mod.rs
cat > src/bin/compact.rs <<'RUST'
fn main() -> anyhow::Result<()> {
    crosslink_engine::flat::compact::run()
}
RUST
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=5
cp Cargo.lock "$work/original.lock"
cargo update --offline -p crosslink-engine --precise 0.1.0
python3 - "$work/original.lock" <<'PY'
import sys,tomllib
def crates(p):
    with open(p, 'rb') as f:
        return {(d['name'], d['version']):d for d in tomllib.load(f)['package']}
old=crates(sys.argv[1])
new=crates("Cargo.lock")
driver=new.pop(("rust-roster","0.1.0"))
assert 'source' not in driver and 'dependencies' not in driver
deps=new['crosslink-engine','0.1.0']['dependencies']
deps.remove('blake3')
deps.remove('rust-roster')
if old != new:
    raise SystemExit("Unexpected lockfile changes")
PY
cargo build --locked --offline --release --target-dir "$work/target" --bin compact
