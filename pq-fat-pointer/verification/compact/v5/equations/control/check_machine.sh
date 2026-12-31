#!/usr/bin/env bash
# LEAN_PATH includes stock GkrWiring.Run, FlatTranspose.Packed, FlatTranspose.Blocks
# and their verified dependencies.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/machine.sha256")
cd "$2"
mkdir GkrMachine
cp "$src"/GkrMachine/*.lean GkrMachine/
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in Word Weighted Packed Adapter Run Audit; do
    echo "Building GkrMachine.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "GkrMachine/$mod.olean" "GkrMachine/$mod.lean"
done
leanchecker -v GkrMachine
leanchecker --fresh -v GkrMachine.Audit
