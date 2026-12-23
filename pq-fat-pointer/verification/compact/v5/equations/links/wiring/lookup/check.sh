#!/usr/bin/env bash
# Eval.Schedule and FlatTranspose.Scalar must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/Lookup" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Base Seen Terms Rule Single Refine Batch Parallel Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Lookup/$f.olean" "Lookup/$f.lean"
done
leanchecker -v Lookup
leanchecker --fresh -v Lookup.Audit
