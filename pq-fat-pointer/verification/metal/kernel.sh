#!/usr/bin/env bash
# Freshly elaborate the chain model or run the optional Leap development check.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../..")
deps="$root/verification/rust/proofs"
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* || ${2:-stock} != @(stock|leap) ]]; then
    echo "usage: bash kernel.sh NEW_ABSOLUTE_DIRECTORY [stock|leap]" >&2
    exit 2
fi
mode=${2:-stock}
mkdir -- "$1"
work=$(realpath "$1")
project="$work/verification/metal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$deps/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
mkdir -p "$project/.lake" "$work/engine/metal/src"
cp "$root/engine/metal/src/blake3.metal" "$work/engine/metal/src/"
cp "$root/formal/Blake3Chunk.lean" "$project/"
cp "$here"/{Launch,Metal*}.lean "$project/"
cp "$deps"/{lean-toolchain,lake-manifest.json} "$project/"
cd "$project"
# Reuse only pinned third-party dependencies. None of our Lean modules
# come from the earlier roster build or from a Leap workspace.
ln -s "$deps/.lake/packages" .lake/packages
sed -n '1p;/^\[\[require\]\]/,/^subDir =/p' "$deps/lakefile.toml" > lakefile.toml
modules=(Blake3Chunk MetalProgram MetalSource MetalCompression MetalChain MetalGrid Launch MetalHost)
for name in "${modules[@]}"; do
    printf '\n[[lean_lib]]\nname = "%s"\n' "$name" >> lakefile.toml
done
if [[ $mode == leap ]]; then
    leap build --offline -j4 MetalHost MetalSource
    leap --offline lean MetalCases.lean
    exec leap --offline lean MetalAudit.lean
fi
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build MetalHost MetalSource | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > "$work/lean.path"
export LEAN_PATH="$PWD:$(cat "$work/lean.path")"
if [[ $LEAN_PATH == *"/.lake/leap/"* || -e .lake/leap ]]; then
    echo "unexpected Leap path" >&2
    exit 1
fi
for name in "${modules[@]}"; do test -s ".lake/build/lib/lean/$name.olean"; done
"$bin/lean" -t0 -o MetalAudit.olean "$PWD/MetalAudit.lean" | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v MetalAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying MetalAudit with --fresh' "$work/replay.log"
"$bin/lean" --run MetalCases.lean source > "$work/blake3.metal"
cmp "$root/engine/metal/src/blake3.metal" "$work/blake3.metal"
"$bin/lean" --run MetalCases.lean > "$work/lean.tsv"
for f in "$here"/*.lean "$root/formal/Blake3Chunk.lean"; do cmp "$f" "${f##*/}"; done
cmp "$root/engine/metal/src/blake3.metal" "$work/engine/metal/src/blake3.metal"
