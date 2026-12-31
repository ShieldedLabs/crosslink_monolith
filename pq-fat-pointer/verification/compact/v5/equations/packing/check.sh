#!/usr/bin/env bash
# LEAN_PATH contains the checked RustField, RustWide and FlatProtocol modules.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 "$src/project.py" "$top"
cp "$src/ops.rs" .
cp -R "$src/Packing" .
mkdir Packing-emitted
charon rustc --sysroot default --preset=aeneas --start-from crate::packed_coefficients \
  --opaque crate::ops --dest-file packing.llbc -- \
  --crate-type lib --crate-name rust_pack_coeff --edition 2024 --target x86_64-unknown-linux-gnu   -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustPackCoeff -loops-to-rec -warnings-as-errors   -abort-on-error -no-progress-bar -split-files -dest Packing-emitted packing.llbc
for module in Types Funs; do
    cmp "Packing-emitted/$module.lean" "Packing/$module.lean"
done
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs PackWeights Loops Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false \
        -o "Packing/$mod.olean" "Packing/$mod.lean"
done
leanchecker -v Packing
leanchecker --fresh -v Packing.Audit
