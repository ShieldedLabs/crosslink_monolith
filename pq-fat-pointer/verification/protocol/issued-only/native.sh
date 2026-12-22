#!/usr/bin/env bash
# Reproduce the proposed v4 fixtures with this study's engine revision.
# Apply its leanVM patches only in the disposable copy.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../../..")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash native.sh NEW_ABSOLUTE_DIRECTORY [M3_FIXTURES]" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
pinned() {
    (cd "$fixtures"
     head -6 "$root/engine/measurements/blake3/full.sha256" | sha256sum --quiet -c -
     sha256sum --quiet -c "$here/../small.sha256" "$here/../v4.sha256")
}
if [[ $# == 2 ]]; then
    fixtures=$(realpath -e "$2")
    pinned
else
    fixtures=$work
fi
# A concurrent change to the engine must not change a historical replay.
# Use tracked Rust sources only, with no existing build or patched checkout.
rev=6d25581da3c41b43c1e8a5defb49fd030744cca2
mkdir "$work/source"
git -C "$root/.." archive --format=tar "$rev" -- \
    pq-fat-pointer/{engine,statement,lean,blincs,native-blake3} crosslink_zkp_epoch/src/blincs.rs |
    tar -xf - -C "$work/source"
snapshot="$work/source/pq-fat-pointer"
cd "$snapshot/engine"
LEANVM_SOURCE="file://$root/engine/upstream" bash setup.sh
sha256sum --quiet -c "$here/engine.sha256"
cp "$here/../fixtures/vectors.rs" src/flat/vectors.rs
printf '\npub mod vectors;\n' >> src/flat/mod.rs
mkdir -p src/bin
cat > src/bin/vectors.rs <<'RUST'
#[global_allocator]
static ALLOCATOR: allocator::Jemalloc = allocator::Jemalloc;
fn main() -> anyhow::Result<()> {
    crosslink_engine::flat::vectors::run()
}
RUST
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=6 RAYON_NUM_THREADS=16
export RUST_MIN_STACK=8388608
cargo build --locked --offline --release --target-dir "$work/target" --bins
driver="$work/target/release/vectors"
engine="$work/target/release/crosslink-engine"
if [[ $# == 1 ]]; then
    (cd "$snapshot/statement" && cargo build --locked --offline --release \
        --target-dir "$work/inputs" --example fixture --example mask_fixture)
    examples="$work/inputs/release/examples"
fi
cd "$work"
ulimit -c 0
ulimit -v 8388608
for f in s1 s2 s8 s32 s256 h10 h11 sparse; do
    if [[ $# == 1 ]]; then
        case $f in
            sparse)
                "$examples/mask_fixture" 1024 681 3 17 900 < h10.batch > sparse.input
                head -c 238 sparse.input > sparse.public
                tail -c +239 sparse.input > sparse.batch ;;
            h*) "$examples/fixture" 1024 "$f.batch" "$f.public" "${f#h}" ;;
            s*) "$examples/fixture" "${f#s}" "$f.batch" "$f.public" 10 ;;
        esac
        "$engine" flat prove "$f.batch" "$f.proof"
        "$engine" flat verify "$f.public" "$f.proof"
    fi
    "$driver" prove "$fixtures/$f.batch" "$f.v4"
    "$driver" compare "$fixtures/$f.public" "$f.v4" "$fixtures/$f.proof" "$f.fs"
    if [[ $# == 2 ]]; then
        cmp "$fixtures/$f.v4" "$f.v4"
        cmp "$fixtures/$f.fs" "$f.fs"
    fi
    echo "$f generated and verified"
done
# The shared manifest also pins three sparse inputs, checked by pinned.
awk '$2 ~ /[.](v4|fs)$/' "$here/../v4.sha256" | sha256sum --quiet -c -
pinned
echo "All eight public pairs and transcript vectors matched the pinned bytes"
