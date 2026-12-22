#!/usr/bin/env bash
# Offline Apple Silicon test. Every build and patch is confined to NEW_DIR.
set -euo pipefail
if [[ $# -lt 3 || "$1" != /* || "$2" != /* || "$3" != /* ]]; then
    echo "usage: bash run.sh /repo/pq-fat-pointer /v5-fixtures /NEW_DIR [--tile256] [--pgo] [--pairs 20 --threads 6]" >&2
    exit 2
fi
[[ $(uname -sm) == 'Darwin arm64' ]] || { echo 'Requires native macOS arm64' >&2; exit 2; }
[[ $(sysctl -n hw.optional.arm.FEAT_SME2) == 1 && $(sysctl -n hw.optional.arm.SME_BI32I32) == 1 &&
   $(sysctl -n hw.optional.arm.FEAT_SHA3) == 1 ]] ||
    { echo 'Requires SME2, SME_BI32I32 and SHA3' >&2; exit 2; }
here=$(cd "$(dirname "$0")" && pwd -P)
(cd "$here"; shasum -a 256 -c SHA256SUMS)
python3 -c 'import sys; sys.exit(int(sys.version_info < (3, 10)))' ||
    { echo 'Requires Python 3.10 or newer' >&2; exit 2; }
python3 -B "$here/test_measure.py"
pq=$(cd "$1" && pwd -P)
fixtures=$(cd "$2" && pwd -P)
[[ -d "$pq/engine/upstream/.git" ]] || { echo 'Missing local pinned leanVM checkout' >&2; exit 2; }
for f in h10.public h11.public h10.v5 h11.v5; do test -f "$fixtures/$f"; done
mkdir "$3"
out=$(cd "$3" && pwd -P)
shift 3
export GIT_ALLOW_PROTOCOL=file CARGO_NET_OFFLINE=true RUSTUP_AUTO_INSTALL=0
mode="split"
build=release
for arg in "$@"; do
    if [[ "$arg" == --tile256 ]]; then mode=tile256; fi
    if [[ "$arg" == --pgo ]]; then build=pgo; fi
done
if [[ "$build" == pgo ]]; then
    [[ "$out" != *:* && "$out" != *' '* ]] ||
        { echo 'PGO output path must not contain spaces or colons' >&2; exit 2; }
    for f in s8.public s8.v5 sparse.public sparse.v5; do test -f "$fixtures/$f"; done
    test -x "$(rustc --print sysroot)/lib/rustlib/aarch64-apple-darwin/bin/llvm-profdata" ||
        { echo 'Requires matching llvm-tools-preview' >&2; exit 2; }
fi
export CARGO_TARGET_DIR="$out/target" RUST_MIN_STACK=8388608
unset CARGO_ENCODED_RUSTFLAGS RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_TARGET
unset CARGO_PROFILE_RELEASE_LTO CARGO_PROFILE_RELEASE_CODEGEN_UNITS LLVM_PROFILE_FILE
unset CROSSLINK_NO_SME CROSSLINK_SME_TRACE CROSSLINK_SPANS CROSSLINK_GPU_TRACE
unset CROSSLINK_STAGE_RUSAGE CROSSLINK_LOW_MEMORY _RJEM_MALLOC_CONF MALLOC_CONF
export RUSTFLAGS='-Ctarget-cpu=apple-m1' CROSSLINK_NO_GPU=1
repo=$(git -C "$pq" rev-parse --show-toplevel)
rev=$(git -C "$repo" rev-parse HEAD)
tree=$(git -C "$pq" rev-parse "$rev:pq-fat-pointer")
src="$out/source/pq-fat-pointer"
mkdir -p "$src"
git -C "$repo" archive "$tree" engine blincs lean native-blake3 formal statement \
    verification/recursion/upstream-active.sha256 verification/recursion/full/bench.py \
    verification/recursion/full/parents.sha256 verification/compact/v5/cases/certificates.sha256 |
    tar -xf - -C "$src"
if [[ "$build" == pgo ]]; then
    recipe=verification/recursion/full/profile-pair.sh
    git -C "$repo" archive "$tree" "$recipe" | tar -xf - -C "$src"
    (cd "$fixtures" && grep -E '  (s8|sparse)\.(v5|public)$' "$src/verification/compact/v5/cases/certificates.sha256" |
        shasum -a 256 -c -) > "$out/extra-fixtures.log"
    [[ $(wc -l < "$out/extra-fixtures.log") -eq 4 ]]
fi
(cd "$fixtures" && grep -E '  h1[01]\.(v5|public)$' "$src/verification/compact/v5/cases/certificates.sha256" |
    shasum -a 256 -c -) > "$out/fixtures.log"
[[ $(wc -l < "$out/fixtures.log") -eq 4 ]]
{
    echo "$rev"
    uname -sm
    sw_vers
    sysctl hw.ncpu hw.memsize machdep.cpu.brand_string hw.optional.arm.FEAT_SHA3 hw.optional.arm.FEAT_SME2 hw.optional.arm.SME_BI32I32 vm.swapusage
    rustc -Vv
    cargo -V
    python3 --version
    echo "RUSTFLAGS=$RUSTFLAGS"
    rustc -Ctarget-cpu=apple-m1 --print cfg
    echo "mode=$mode"
    echo "build=$build"
    (cd "$here"; shasum -a 256 run.sh train.sh measure.py test_measure.py callback_case.rs source.sha256 apple-whole.patch dispatch.patch tile256.patch)
} > "$out/host.txt"
grep -qx 'host: aarch64-apple-darwin' "$out/host.txt"
grep -qx 'target_feature="aes"' "$out/host.txt"
grep -qx 'target_feature="neon"' "$out/host.txt"
cd "$src/engine"
export LEANVM_SOURCE="file://$pq/engine/upstream"
bash setup.sh > "$out/setup.log" 2>&1
(cd upstream && shasum -a 256 -c "$src/verification/recursion/upstream-active.sha256") > "$out/active.log"
shasum -a 256 -c "$here/source.sha256" > "$out/sources.log"

# Exercise the per-thread SVL check and both real fixed-image backends.
(cd sme && cargo test --locked --offline --release -- --nocapture --test-threads=1) > "$out/sme.log" 2>&1
grep -q 'matrix worker used SME2' "$out/sme.log"
(cd sme && CROSSLINK_NO_SME=1 cargo test --locked --offline --release -- --nocapture --test-threads=1) > "$out/portable.log" 2>&1
grep -q 'matrix worker used portable' "$out/portable.log"
(cd proof-hash && cargo test --locked --offline --release --test stream -- --ignored --test-threads=1) > "$out/stream.log" 2>&1
grep -q 'streaming_fixed_images_match_blake3 ... ok' "$out/stream.log"
(cd proof-hash && cargo test --locked --offline --release --test neon -- --test-threads=1) > "$out/neon.log" 2>&1
grep -q 'neon_four_row_kernel_matches_keyed_blake3 ... ok' "$out/neon.log"

build_pair() {
    # Rebuild the same executable under identical release flags.
    cargo build --offline --locked --release --example full_pair > "$out/$1.build.log" 2>&1
    cp "$out/target/release/examples/full_pair" "$out/$1"
}
if [[ "$build" == pgo ]]; then
    # An unprofiled, unmodified release reader checks both training sets.
    build_pair training-reader
    (cd "$out" && shasum -a 256 training-reader > training-reader.sha256)
fi
comparison=apple-whole
expected=128
if [[ "$mode" == tile256 ]]; then
    git -C upstream apply --check "$here/apple-whole.patch"
    git -C upstream apply "$here/apple-whole.patch"
    comparison=tile256
    expected=256
fi
for label in reference candidate; do
    if [[ "$label" == candidate ]]; then
        git -C upstream apply --check "$here/$comparison.patch"
        git -C upstream apply "$here/$comparison.patch"
    fi
    shasum -a 256 sme/src/lib.rs examples/full_pair.rs upstream/crates/prover/pcs/src/{whir.rs,ntt/encode.rs,ntt/tests.rs} > "$out/$label.sha256"
    if [[ "$build" == pgo ]]; then
        bash "$here/train.sh" "$out" "$fixtures" "$label" > "$out/$label.build.log" 2>&1
    else
        build_pair "$label"
    fi
    # Diagnostics always use plain releases, outside the training profiles.
    patch -p1 -F 0 -f < "$here/dispatch.patch" > "$out/$label.diagnostic-apply.log"
    build_pair "$label-diag"
    patch -p1 -F 0 -R -f < "$here/dispatch.patch" > "$out/$label.diagnostic-revert.log"
    shasum -a 256 -c "$out/$label.sha256"
done
# Upstream may refresh its own scratch lockfile for local path dependencies.
test_src=upstream/crates/prover/pcs/src/ntt/tests.rs
cp "$test_src" "$out/test-original.rs"
cat "$here/callback_case.rs" >> "$test_src"
(cd upstream && EXPECTED_SPLIT_TILE="$expected" CROSSLINK_POOL_THREADS=1 RAYON_NUM_THREADS=1 \
    cargo test --offline --release -p pcs --lib ntt::tests:: -- --test-threads=1) > "$out/pcs.log" 2>&1
cp "$out/test-original.rs" "$test_src"
shasum -a 256 -c "$out/candidate.sha256"
grep -q 'apple_split_merkle_callback_coverage ... ok' "$out/pcs.log"
grep -q 'split_lead_matches_scalar_including_the_full_parent_domain ... ok' "$out/pcs.log"
grep -q 'split49_delivers_padded_rows_and_reopens_the_same_words ... ok' "$out/pcs.log"
python3 -B "$here/measure.py" "$out" "$fixtures" "$@"
