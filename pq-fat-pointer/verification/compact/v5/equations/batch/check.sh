#!/usr/bin/env bash
# LEAN_PATH contains the stock RustField scalar bridge and FlatProtocol.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 "$src/project.py" "$top"
cp "$src/field.rs" .
cp -R "$src/Batch" .
mkdir generated
charon rustc --sysroot default --preset=aeneas --start-from crate::batch_slice --start-from crate::claim_eq \
  --opaque crate::field --dest-file batch.llbc -- --crate-type lib --crate-name rust_batch \
  --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustBatch -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated batch.llbc
cmp generated/Types.lean Batch/Types.lean
cmp generated/Funs.lean Batch/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Bridge Equality Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Batch/$mod.olean" "Batch/$mod.lean"
done
leanchecker -v Batch
leanchecker --fresh -v Batch.Audit
