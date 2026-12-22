#!/usr/bin/env bash
# Recreate the observations in an isolated source tree and check the public
# files again in new CLI processes. No production checkout is edited.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
  echo "usage: bash cases.sh NEW_ABSOLUTE_DIRECTORY" >&2
  exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
ulimit -c 0
bash "$here/prepare.sh" "$work/driver" | tee "$work/prepare.log"
cd "$work/driver/src/engine"
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS REC_CASES REC_SEED
export CARGO_TARGET_DIR="$work/target" RUST_TEST_THREADS=1 CROSSLINK_NO_GPU=1
export CARGO_BUILD_JOBS=6 CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
export RAYON_NUM_THREADS=4
rustc --version
cargo --version
# Run the existing suite separately from the test-only observation hook.
cargo test --offline --release --locked --lib -- flat::recursion:: \
  --skip recursion_agreement --test-threads=1 2>&1 | tee "$work/unit.log"
grep -q 'test result: ok. 8 passed' "$work/unit.log"
cargo test --offline --release --locked --test merge -- \
  --include-ignored --test-threads=1 2>&1 | tee "$work/merge.log"
grep -q 'test result: ok. 5 passed' "$work/merge.log"
export REC_CASES="$work/cases" REC_SEED="$work/original-seed.bin"
cargo test --offline --release --locked --lib -- \
  flat::recursion::tree::recursion_agreement::compare_v3 --exact --test-threads=1 \
  2>&1 | tee "$work/driver.log"
grep -q 'test result: ok. 1 passed' "$work/driver.log"
unset REC_SEED
python3 -B "$here/verify.py" "$work/target/release/crosslink-engine" "$REC_CASES" |
  tee "$work/verify.log"
(cd "$REC_CASES" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum) \
  > "$work/observations.sha256"
(cd "$work" && sha256sum -c "$here/cases.sha256")
