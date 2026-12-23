#!/usr/bin/env bash
# LEAN_PATH includes stock GkrControl.Run, Eq.Agreement, FlatTranspose.Forward
# and their verified dependencies.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/wiring.sha256")
cd "$2"
mkdir GkrWiring
cp "$src"/GkrWiring/*.lean GkrWiring/
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in Bounds Powers Storage Terminal Adapter Run Audit; do
    echo "Building GkrWiring.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "GkrWiring/$mod.olean" "GkrWiring/$mod.lean"
done
leanchecker -v GkrWiring
leanchecker --fresh -v GkrWiring.Audit
