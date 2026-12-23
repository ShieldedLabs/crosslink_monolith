#!/usr/bin/env bash
# Lookup.Parallel, FlatTranspose.NativeBase and RustActive.Prefix must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/Window" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Lanes Tile Worker Patch Finish Correct Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Window/$f.olean" "Window/$f.lean"
done
leanchecker -v Window
leanchecker --fresh -v Window.Audit
