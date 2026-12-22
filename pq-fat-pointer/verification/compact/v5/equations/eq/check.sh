#!/usr/bin/env bash
# LEAN_PATH must contain stock RustWide.Bridge and RustField.EqTable.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 "$src/project.py" "$top"
cp "$src/ops.rs" .
cp -R "$src/Eq" .
charon rustc --sysroot default --preset=aeneas --start-from crate::eq_table_checked --opaque crate::ops \
    --dest-file eq.llbc -- --crate-type lib --crate-name rust_eq_checked --edition 2024 \
    --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
# The split imports are named after the output directory.
mkdir generated
(cd generated && mkdir Eq && aeneas -backend lean -namespace RustEqChecked -loops-to-rec \
    -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest Eq ../eq.llbc)
cmp generated/Eq/Types.lean Eq/Types.lean
cmp generated/Eq/Funs.lean Eq/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Double Lower Agreement Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Eq/$mod.olean" "Eq/$mod.lean"
done
leanchecker -v Eq
leanchecker --fresh -v Eq.Audit
