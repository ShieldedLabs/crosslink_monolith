#!/usr/bin/env bash
# New project for either Leap development or an independent official run.
# The Clean and Aeneas projects use different pinned dependency trees.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../..")
if [[ $# -lt 1 || $# -gt 3 || $1 != /* || $1 == *:* ||
      ${2:-stock} != @(stock|leap) || ${3:-model} != @(model|host|full) ]]; then
  echo "usage: bash kernel.sh NEW_ABSOLUTE_DIRECTORY [stock|leap] [model|host|full]" >&2
  exit 2
fi
mode=${2:-stock}
kind=${3:-model}
mkdir -- "$1"
work=$(realpath "$1")
if [[ $kind == model ]]; then
  deps=$root/formal
  modules=(RecFrame RecReference RecSchedule RecSparse RecCircuit RecWalk RecContract RecCapacity RecBundle
    RecLayout RecWires RecTokens RecOpenings RecSuffix RecPacked RecSegments RecBatching
    RecLinks RecSoundness RecDestinations RecRelay RecCredit RecPhysical RecPlaced)
  targets=(RecPlaced RecCredit)
  audit=RecAudit
  sources=("$deps"/*.lean)
  for name in "${modules[@]}" "$audit"; do sources+=("$here/$name.lean"); done
elif [[ $kind == full ]]; then
  deps=$root/formal
  modules=(FullStaging FullTensor FullPacked FullCorrelation FullPackOp FullProjection FullTranslation FullAlign FullTopWeights FullSplit FullEmission)
  targets=(FullStaging FullTensor FullPacked FullCorrelation FullPackOp FullProjection FullTranslation FullAlign FullTopWeights FullSplit FullEmission)
  audit=FullAudit
  sources=("$deps/Wiring.lean" "$here/full"/{FullStaging,FullTensor,FullPacked,FullCorrelation,FullPackOp,FullProjection,FullTranslation,FullAlign,FullTopWeights,FullSplit,FullEmission,FullAudit,EmissionCases,SplitCases}.lean)
else
  deps=$root/verification/rust/proofs
  modules=(RecLayout Geometry HostProof)
  targets=(HostProof)
  audit=HostAudit
  sources=("$here/RecLayout.lean" "$here/host"/{Geometry,HostProof,HostAudit}.lean)
fi
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$deps/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
ulimit -c 0
mkdir -p "$work/formal/.lake"
cd "$work/formal"
cp "${sources[@]}" "$deps"/{lean-toolchain,lake-manifest.json} .
ln -sT "$deps/.lake/packages" .lake/packages
if [[ $kind != host ]]; then
  cp "$deps/lakefile.toml" .
else
  sed -n '1p;/^\[\[require\]\]/,/^subDir =/p' "$deps/lakefile.toml" > lakefile.toml
fi
for name in "${modules[@]}"; do
  printf '\n[[lean_lib]]\nname = "%s"\n' "$name" >> lakefile.toml
done
if [[ "$mode" == leap ]]; then
  leap build --offline -j4 "${targets[@]}"
  exec leap --offline lean "$audit.lean"
fi
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build "${targets[@]}" | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > "$work/lean.path"
mkdir "$work/audit"
export LEAN_PATH
LEAN_PATH="$work/audit:$(cat "$work/lean.path")"
[[ $LEAN_PATH != *"/.lake/leap/"* && ! -e .lake/leap ]]
for name in "${modules[@]}"; do
  test -s ".lake/build/lib/lean/$name.olean"
done
"$bin/lean" -t0 -o "$work/audit/$audit.olean" "$audit.lean" | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v "$audit" 2>&1 | tee "$work/replay.log"
grep -Fxq "replaying $audit with --fresh" "$work/replay.log"
if [[ $kind == full ]]; then
  "$bin/lean" -t0 SplitCases.lean | tee "$work/split.log"
  "$bin/lean" -t0 EmissionCases.lean | tee "$work/emission.log"
  # --fresh checks FullAudit and its entire import closure, and only
  # prints the root. Also check each of the local modules by name.
  "$bin/leanchecker" -v Wiring FullStaging FullTensor FullPacked FullCorrelation FullPackOp FullProjection FullTranslation FullAlign FullTopWeights FullSplit FullEmission 2>&1 | tee "$work/modules.log"
  for module in Wiring FullStaging FullTensor FullPacked FullCorrelation FullPackOp FullProjection FullTranslation FullAlign FullTopWeights FullSplit FullEmission; do
    grep -Fxq "replaying $module" "$work/modules.log"
  done
fi
for file in "${sources[@]}"; do cmp "$file" "${file##*/}"; done
