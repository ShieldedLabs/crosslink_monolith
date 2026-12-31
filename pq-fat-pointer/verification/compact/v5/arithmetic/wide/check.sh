#!/usr/bin/env bash
# As in RustField/check.sh, with its output folder on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
crates=$(realpath "$1")
mkdir -- "$2"
cd "$2"
mkdir field
cp "$crates/verifier/src/field.rs" verifier_field.rs
cp "$crates/prover/primitives/src/field/"{gf2_64,gf2_64x3}.rs field/
sha256sum -c <<'END'
bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  verifier_field.rs
e6933d165246dff89eae27282664843747e0b87fcd38a83e0661c5589bc6fe88  field/gf2_64.rs
0aa9dcbef8b17a7c25bdd073dd4749d76e2585f0d88db50950465e503b2cdcef  field/gf2_64x3.rs
END
cp "$src/lib.rs" .
cp -R "$src/RustWide" .
charon rustc --sysroot default --preset=aeneas --start-from crate::add --start-from crate::mul \
  --dest-file rust_wide.llbc -- --crate-type lib --crate-name rust_wide --edition 2024 \
  --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustWide -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -dest . rust_wide.llbc
cmp Types.lean RustWide/Types.lean
cmp Funs.lean RustWide/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Bridge Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustWide/$f.olean" "RustWide/$f.lean"
done
leanchecker -v RustWide
leanchecker --fresh -v RustWide.Audit
