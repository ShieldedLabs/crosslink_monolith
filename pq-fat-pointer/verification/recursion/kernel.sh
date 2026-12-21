#!/usr/bin/env bash
# New project for either Leap development or the independent official run.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../..")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* || ${2:-stock} != @(stock|leap) ]]; then
  echo "usage: bash kernel.sh NEW_ABSOLUTE_DIRECTORY [stock|leap]" >&2
  exit 2
fi
mode=${2:-stock}
mkdir -- "$1"
work=$(realpath "$1")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$root/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
ulimit -c 0
mkdir -p "$work/formal/.lake"
cd "$work/formal"
cp "$root"/formal/{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} .
ln -sT "$root/formal/.lake/packages" .lake/packages
modules=(RecFrame RecReference RecSchedule RecSparse RecCircuit RecWalk RecContract RecCapacity RecBundle)
for name in "${modules[@]}"; do
  cp "$here/$name.lean" .
  printf '\n[[lean_lib]]\nname = "%s"\n' "$name" >> lakefile.toml
done
cp "$here/RecAudit.lean" .
if [[ "$mode" == leap ]]; then
  leap build --offline -j4 RecBundle
  exec leap --offline lean RecAudit.lean
fi
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build RecBundle | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > "$work/lean.path"
mkdir "$work/audit"
export LEAN_PATH="$work/audit:$(cat "$work/lean.path")"
[[ $LEAN_PATH != *"/.lake/leap/"* && ! -e .lake/leap ]]
for name in "${modules[@]}" MergeAuth; do
  test -s ".lake/build/lib/lean/$name.olean"
done
"$bin/lean" -t0 -o "$work/audit/RecAudit.olean" RecAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v RecAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying RecAudit with --fresh' "$work/replay.log"
for mod in "${modules[@]}" RecAudit; do cmp "$here/$mod.lean" "$mod.lean"; done
for file in "$root/formal"/*.lean; do cmp "$file" "${file##*/}"; done
