#!/usr/bin/env bash
# NativePlan.Control, NativeInstance, PathLink and LinksTape.Read must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/NativeWire" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Instance Tables Worker Output Checked Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "NativeWire/$f.olean" "NativeWire/$f.lean"
done
leanchecker -v NativeWire
leanchecker --fresh -v NativeWire.Audit
