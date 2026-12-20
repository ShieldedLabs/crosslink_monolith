#!/usr/bin/env bash
# Always re-elaborate local proofs with the pinned official Lean. Development
# caches (Leap or Lake) must not allow this check to skip a changed theorem.
set -euo pipefail
cd "$(dirname "$0")"
root=$PWD
kernel_only=false
fresh=false
for arg in "$@"; do
  case "$arg" in
    --kernel-only) kernel_only=true ;;
    --replay-imports) fresh=true ;;
    *) echo "usage: $0 [--kernel-only] [--replay-imports]" >&2; exit 2 ;;
  esac
done

unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH"
export LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-5}
"$bin/lean" --version

# Keep dependency artifacts separate from all local outputs. A first
# invocation may need to fetch and build the pinned packages.
if [[ ! -d .lake/packages ]]; then
  "$bin/lake" build
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cp ./*.lean lean-toolchain lakefile.toml lake-manifest.json "$work/"
mkdir "$work/.lake"
ln -s "$root/.lake/packages" "$work/.lake/packages"
cd "$work"
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/.lake/cache"
"$bin/lake" --no-cache build

official_lean() {
  "$bin/lake" env "$bin/lean" -t0 "$@"
}
out=.lake/build/lib/lean
modules=()
for file in "$out"/*.olean; do
  name=${file##*/}
  modules+=("${name%.olean}")
done
official_lean -o "$out/Audit.olean" Audit.lean | tee "$work/audit.log"
python3 "$root/check-registry.py" "$work"
# Explicit module names are essential because the proof libraries have
# different roots. Without arguments leanchecker only selects FatPointer.
"$bin/lake" env "$bin/leanchecker" -v "${modules[@]}"
if "$fresh"; then
  "$bin/lake" env "$bin/leanchecker" --fresh -v Audit
fi
if "$kernel_only"; then exit 0; fi

official_lean --run UnrankVectors.lean | diff -u "$root/unrank.tsv" -
official_lean --run EncodingVectors.lean | diff -u "$root/encoding.tsv" -
official_lean --run MergeVectors.lean | diff -u "$root/merge.tsv" -
official_lean --run FlatVectors.lean | diff -u "$root/flat.tsv" -
official_lean --run Vectors.lean | diff -u "$root/vectors.tsv" -
official_lean --run WotsVectors.lean | diff -u "$root/wots.tsv" -
official_lean --run Blake3Vectors.lean | diff -u "$root/blake3.tsv" -
# Compare the live witness and linear forms without storing the full stream.
(cd "$root/../engine" && cargo run --release --locked --example compression_vectors) |
  official_lean --run CheckCompression.lean
(cd "$root/../engine" && cargo run --release --locked --example wire_matrix) |
  official_lean --run CheckWireMatrix.lean
cd "$root"

# A successful cargo exit alone also permits zero matching tests.
rust_check() {
  local name=$1
  shift
  cargo test --locked "$@" -- "$name" --exact --include-ignored --format pretty --color never | tee "$work/rust-test"
  if ! grep -Fxq "test $name ... ok" "$work/rust-test"; then
    echo "Required agreement test $name did not run successfully" >&2
    exit 1
  fi
}
RUSTFLAGS='-C target-cpu=native' rust_check circuit::tests::clean_adder_agreement \
  --release --manifest-path ../native-blake3/Cargo.toml --lib
rust_check batch::tests::flat_calls_match_guest_lookups --release --manifest-path ../lean/Cargo.toml --lib
rust_check tests::wots_schedule_agrees_with_lean --manifest-path ../blincs/Cargo.toml --lib
rust_check agrees_with_lean --manifest-path ../statement/Cargo.toml --test agreement
cd ../engine
rust_check flat::recursion::tests::unranking_agrees_with_lean --release --lib
rust_check flat::recursion::tree::tests::authentication_agrees_with_lean --release --lib
rust_check flat::roster_agreement::flat_roster_agrees_with_lean --release --lib
rust_check flat::tests::active_selector_matches_dense_evaluation --release --lib
rust_check gkr::tests::both_layers_match_direct_wires_and_slices --release --lib
rust_check flat::packing::packing_matches_virtual_and_physical_bit_slices --release --lib
rust_check flat::packing::ring_switch_matches_direct_packed_words --release --lib
