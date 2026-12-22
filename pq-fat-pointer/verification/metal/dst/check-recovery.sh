#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -- "${1:?provide a fresh absolute directory}"
work=$(realpath "$1")
export CARGO_TARGET_DIR="$work/target"
cargo test --locked --release
cargo run --locked --release -- --recover --seeds 0..100000 > "$work/recovery.tsv"
cmp recovery.tsv "$work/recovery.tsv"
awk -F '\t' 'NR>2 {if ($2!=100000 || $5+$6!=0 || $7!=$2 || $14!=0) exit 1} END {if(NR!=8) exit 1}' "$work/recovery.tsv"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN=$(cat ../ntt/lean-toolchain)
bin=$(dirname "$(elan which lean)")
cp Recovery.lean "$work"
cd "$work"
export LEAN_PATH="$work"
"$bin/lean" -o Recovery.olean Recovery.lean
"$bin/leanchecker" --fresh -v Recovery 2>&1 | tee replay.log
grep -Fxq 'replaying Recovery with --fresh' replay.log
printf '%s\n' 'import Recovery' '#print axioms MetalRecovery.retry' > Audit.lean
"$bin/lean" Audit.lean | tee audit.log
if grep -q sorryAx audit.log; then exit 1; fi
