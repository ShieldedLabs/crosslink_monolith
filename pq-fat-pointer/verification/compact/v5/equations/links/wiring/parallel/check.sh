#!/usr/bin/env bash
# DigestWindow.Native must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
mkdir -- "$1"
cd "$1"
cp -R "$src/LinkParallel" .
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Join Order Total Checked Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "LinkParallel/$f.olean" "LinkParallel/$f.lean"
done
leanchecker -v LinkParallel
leanchecker --fresh -v LinkParallel.Audit
