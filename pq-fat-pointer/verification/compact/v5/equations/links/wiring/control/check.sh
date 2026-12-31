#!/usr/bin/env bash
# Window.Correct and FlatLink.Controller must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/LinkRun" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Normalize Native Control Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "LinkRun/$f.olean" "LinkRun/$f.lean"
done
leanchecker -v LinkRun
leanchecker --fresh -v LinkRun.Audit
