#!/usr/bin/env bash
# ChainStep.Layer and LinkRun.Control must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/NativePlan" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Base Primitives Fixed Front Fors Forest Crown Upper Layer Signature Piece Batch Control Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "NativePlan/$f.olean" "NativePlan/$f.lean"
done
leanchecker -v NativePlan
leanchecker --fresh -v NativePlan.Audit
