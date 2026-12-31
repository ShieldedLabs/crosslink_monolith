#!/usr/bin/env bash
set -euo pipefail
src=$(dirname "$(realpath "$0")")
base=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$base/FlatTranspose" .
cp -R "$src/FlatTranspose" .
export LEAN_PATH="$PWD:$LEAN_PATH"
mods=(Primitive Compiler Scheduled Eval Simulation Rounds Forward ForwardAudit)
for f in "${mods[@]}"; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "FlatTranspose/$f.olean" "FlatTranspose/$f.lean"
done
leanchecker -v "${mods[@]/#/FlatTranspose.}"
leanchecker --fresh -v FlatTranspose.ForwardAudit
