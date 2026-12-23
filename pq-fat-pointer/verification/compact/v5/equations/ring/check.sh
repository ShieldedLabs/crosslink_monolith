#!/usr/bin/env bash
# LEAN_PATH contains the stock RustSquare, arithmetic bundle and FlatProtocol.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 "$src/project.py" "$top"
cp "$src/field.rs" .
cp -R "$src/Ring" .
mkdir generated
charon rustc --sysroot default --preset=aeneas --start-from crate::ring_query \
  --opaque crate::field --dest-file ring.llbc -- --crate-type lib --crate-name rust_ring \
  --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustRing -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated ring.llbc
cmp generated/Types.lean Ring/Types.lean
cmp generated/Funs.lean Ring/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in Algebra TypesExternal Types FunsExternal Funs Basic Polynomial Generator Target \
  Expansion Mapped Coefficients Basis MapLaw Correspondence Query Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Ring/$mod.olean" "Ring/$mod.lean"
done
leanchecker -v Ring
leanchecker --fresh -v Ring.Audit
