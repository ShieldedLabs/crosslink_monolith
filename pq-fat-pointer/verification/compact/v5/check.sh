#!/usr/bin/env bash
# Use a fresh directory. Dependency pins and the original register remain shared.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [OLD_FIXTURES]" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
if [[ $# == 2 ]]; then
    old=$(realpath -e "$2")
else
    old="$work/old"
    bash "$here/../../protocol/issued-only/native.sh" "$old"
fi
bash "$here/kernel.sh" "$work/check"
cmp "$work/check/audit.log" "$here/declarations.txt"
bash "$here/cases/native.sh" "$work/native" "$old"
cd "$here/../node"
CARGO_TARGET_DIR="$work/node" CARGO_BUILD_JOBS=5 cargo +1.94.0 test --locked --offline
cd "$work/check/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<lean-toolchain)
LEAN_PATH=$(<lean.path)
lean=$(elan which lean)
"$lean" -s 262144 --run "$here/../node/Fixture.lean" "$here/../node/tests/bytes.tsv"
mkdir requests
"$lean" -s 1048576 --run "$here/cases/DriverCases.lean" compare "$work/native/output/s1" full \
    | tee "$work/mixed.tsv"
cmp "$work/mixed.tsv" "$here/cases/mixed.tsv"
(
    ulimit -v 8388608
    "$work/native/target/release/examples/compact_decisions" requests "$here/cases/mixed.tsv"
) > "$work/decisions.tsv"
cmp "$work/decisions.tsv" "$work/mixed.tsv"
echo 'V5 checks complete. Independent Lean, translated Rust with Lean backend and native Rust agree.'
