#!/usr/bin/env bash
# Reconstruct the complete native scalar and path logs in independent processes.
# These files are test diagnostics. They are not recursive public inputs.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
top=$(realpath "$here/../../../..")
if [[ $# != 3 || $1 != /* || $2 != /* || $3 != /* || "$1$2$3" == *:* ]]; then
    echo "usage: bash storage.sh STOCK_CHECK NATIVE_FIXTURES NEW_DIRECTORY" >&2
    exit 2
fi
project=$(realpath -e "$1/formal")
native=$(realpath -e "$2")
mkdir -- "$3"
out=$(realpath -e "$3")
mkdir "$out/rust" "$out/lean"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$project/lean-toolchain")
LEAN_PATH=$(<"$project/lean.path")
bin=$(dirname "$(elan which lean)")
[[ $LEAN_PATH != *"/.lake/leap/"* && ! -e "$project/.lake/leap" ]]
grep -Fxq 'replaying WideAudit with --fresh' "$1/replay.log"
cmp "$1/audit.log" "$here/../declarations.txt"
(cd "$project"; sha256sum --quiet -c "$1/model.sha256")
(cd "$native/output"; sha256sum --quiet -c "$here/certificates.sha256")

# Only the disposable copy contains the diagnostic test. Both calls in
# the probe use the real, unmodified production verifier implementation.
cp -a --reflink=auto "$native/source/pq-fat-pointer" "$out/source"
(
    cd "$out/source/engine"
    cmp src/flat/v5.rs "$top/engine/src/flat/v5.rs"
    diff -qr src/flat/v5 "$top/engine/src/flat/v5"
    (cd upstream; sha256sum --quiet -c "$top/verification/recursion/upstream-active.sha256")
    cat "$here/storage.rs" >> src/flat/v5.rs
    ulimit -v 8388608
    ulimit -c 0
    unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
    export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR="$out/target"
    export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
    export CROSSLINK_POOL_THREADS=4 RAYON_NUM_THREADS=4 CROSSLINK_NO_GPU=1
    export V5_STORED_FIXTURES="$native/output" V5_STORED_OUTPUT="$out/rust"
    cargo test --offline --release --locked --lib flat::v5::stored_reads::fixture_records \
        -- --exact --nocapture --test-threads=1 | tee "$out/rust.log"
    grep -Fq '1 passed; 0 failed' "$out/rust.log"
)
(cd "$out/rust"; sha256sum --quiet -c "$here/storage.sha256")

# As elsewhere in the audit the Lean runtime maps dependencies including
# Mathlib. The address-space limit above is for the native child process.
stored() {
    local stem=$1
    "$bin/lean" -j1 -s 1048576 --run "$here/Stored.lean" "$native/output" "$out/lean" "$stem" \
        > "$out/$stem.log" || return 1
    cmp "$out/lean/$stem.record" "$out/rust/$stem.record"
}
export -f stored
export bin here native out
jobs=${V5_CHECK_JOBS:-4}
[[ "$jobs" =~ ^[1-9][0-9]*$ ]] || { echo 'Expected a positive V5_CHECK_JOBS' >&2; exit 2; }
printf '%s\n' h10 h11 sparse s256 s32 s8 s2 s1 | xargs -n 1 -P "$jobs" bash -c 'stored "$1"' _
(cd "$out/lean"; sha256sum -c "$here/storage.sha256")
echo 'All eight complete native storage records match the independent Lean reconstruction.'
