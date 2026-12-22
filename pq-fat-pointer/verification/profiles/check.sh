#!/usr/bin/env bash
# Keep suite development and stock replay separate from the published M2 project.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$PWD
mode=official
if [[ ${1:-} == --leap ]]; then
    mode=leap
    shift
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash profiles/check.sh [--leap] NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath -- "$1")
mkdir -p "$work/formal/.lake"
cp -L ../formal/{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} "$work/formal/"
ln -s "$v/../formal/.lake/packages" "$work/formal/.lake/packages"
cp profiles/{FlatSuite,BlincsReference,SuiteAudit,SuiteCases}.lean "$work/formal/"
cd "$work/formal"
printf '\n[[lean_lib]]\nname = "FlatSuite"\n\n[[lean_lib]]\nname = "BlincsReference"\n' >> lakefile.toml
if [[ $mode == leap ]]; then
    leap build --offline BlincsReference
    exit 0
fi

unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=${LEAN_NUM_THREADS:-6} RUST_MIN_STACK=${RUST_MIN_STACK:-8388608}
"$bin/lean" --version
"$bin/lake" --no-cache build BlincsReference FlatRosterComparison | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
LEAN_PATH="$PWD:$(cat lean.path)"
"$bin/lean" -t0 -o SuiteAudit.olean SuiteAudit.lean | tee "$work/audit.log"
cmp "$work/audit.log" "$v/profiles/declarations.txt"
"$bin/leanchecker" --fresh -v SuiteAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying SuiteAudit with --fresh' "$work/replay.log"

cd "$v"
cargo test --locked --offline --manifest-path rust/Cargo.toml
cargo build --locked --offline --release --manifest-path rust/Cargo.toml --example roster
python3 -B check_application.py --formal "$work/formal" --lean "$bin/lean" \
    --evidence "$work/vote.tsv" | tee "$work/agreement.log"
for h in 10 11; do
    ../statement/target/release/examples/fixture 2 "$work/$h.batch" "$work/$h.public" "$h"
done
cd "$work/formal"
"$bin/lean" -t0 --run SuiteCases.lean "$work/10.public" "$work/10.batch" \
    "$work/11.public" "$work/11.batch" | tee "$work/selector.log"
for f in FlatSuite BlincsReference SuiteAudit SuiteCases; do
    cmp "$f.lean" "$v/profiles/$f.lean"
done
