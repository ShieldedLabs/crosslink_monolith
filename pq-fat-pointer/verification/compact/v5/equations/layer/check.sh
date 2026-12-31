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
cp -R "$src/GkrLayer" .
mkdir GkrLayer-emitted
charon rustc --sysroot default --preset=aeneas --start-from crate::read_layer   --opaque crate::ops --include crate::ops::E --dest-file layer.llbc --   --crate-type lib --crate-name rust_gkr_layer --edition 2024 --target x86_64-unknown-linux-gnu   -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustGkrLayer -loops-to-rec -warnings-as-errors   -abort-on-error -no-progress-bar -split-files -dest GkrLayer-emitted layer.llbc
for module in Types Funs; do
    sed 's/import Layer\./import GkrLayer./' "GkrLayer-emitted/$module.lean" |
        cmp - "GkrLayer/$module.lean"
done
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs LayerProof Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false         -o "GkrLayer/$mod.olean" "GkrLayer/$mod.lean"
done
leanchecker -v GkrLayer
leanchecker --fresh -v GkrLayer.Audit
