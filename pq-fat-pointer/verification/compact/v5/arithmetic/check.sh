#!/usr/bin/env bash
# Rebuild source projections and replay their proofs with the stock kernel.
set -euo pipefail
here=$(dirname "$(realpath "$0")")
root=$(realpath "$here/../../../..")
v5=$(realpath "$1")
out=$2
[[ $out == /* && $out != *:* ]]
grep -Fxq 'replaying WideAudit with --fresh' "$v5/replay.log"
[[ ! -e "$v5/formal/.lake/leap" ]]
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$root/formal/lean-toolchain")
lean_bin=$(dirname "$(elan which lean)")
roster="$root/verification/rust"
tool_dir=${ROSTER_TOOL_HOME:-$roster/.toolchain}
export PATH="$lean_bin:$tool_dir/dist:$PATH"
export RUSTUP_HOME="$tool_dir/rustup" RUSTUP_TOOLCHAIN RUSTUP_AUTO_INSTALL=0
RUSTUP_TOOLCHAIN=$(python3 -c 'import sys,tomllib;print(tomllib.load(open(sys.argv[1],"rb"))["pins"]["nightly"])' "$roster/extraction.toml")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
base=$(<"$v5/formal/lean.path")
[[ $base != *"/.lake/leap/"* ]]
engine="$root/engine"
crates="$engine/upstream/crates"
mkdir -- "$out"
export LEAN_PATH="$base"
bash "$here/scalar/check.sh" "$crates/verifier/src/field.rs" "$out/scalar"
export LEAN_PATH="$out/scalar:$base"
bash "$here/wide/check.sh" "$crates" "$out/wide"
bash "$here/host/check.sh" "$engine" "$out/host"
export LEAN_PATH="$out/wide:$out/scalar:$out/host:$base"
bash "$here/neon/check.sh" "$crates" "$out/neon" "$out/host"
bash "$here/ymm/check.sh" "$crates" "$out/ymm"
export LEAN_PATH="$out/ymm:$LEAN_PATH"
bash "$here/xmm/check.sh" "$crates" "$out/xmm"
export LEAN_PATH="$out/xmm:$out/neon:$LEAN_PATH"
bash "$here/mixed/check.sh" "$crates" "$out/mixed" "$out/host"
export LEAN_PATH="$base"
bash "$here/bundle/check.sh" "$out/bundle" "$out"/{scalar,wide,host,neon,ymm,xmm,mixed}
export LEAN_PATH="$out/bundle:$base"
bash "$here/scaler/check.sh" "$crates/verifier/src" "$out/scaler"
bash "$here/active/check.sh" "$engine" "$out/active"
bash "$here/square/check.sh" "$crates/verifier/src/field.rs" "$out/square"
