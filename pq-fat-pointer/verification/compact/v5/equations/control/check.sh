#!/usr/bin/env bash
# LEAN_PATH supplies the checked GkrTape and native arithmetic modules.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 -B "$src/project.py" "$top"
cp "$src/ops.rs" .
mkdir GkrControl generated
cp "$src"/GkrControl/*.lean GkrControl/
charon rustc --sysroot default --preset=aeneas --start-from crate::verify_scaled \
  --opaque crate::ops --include crate::ops::E --dest-file gkr_control.llbc -- \
  --crate-type lib --crate-name rust_gkr_control --edition 2024 --target x86_64-unknown-linux-gnu \
  -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustGkrControl -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated gkr_control.llbc
cmp generated/Types.lean GkrControl/Types.lean
# Bind the two parameterized external operations without editing any expression.
[[ $(grep -cx 'namespace RustGkrControl' generated/Funs.lean) == 1 ]]
sed '/^namespace RustGkrControl$/a variable [Callbacks]' generated/Funs.lean | cmp - GkrControl/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Arithmetic Linear Opening Controller Run Audit; do
    echo "Building GkrControl.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "GkrControl/$mod.olean" "GkrControl/$mod.lean"
done
leanchecker -v GkrControl
leanchecker --fresh -v GkrControl.Audit
