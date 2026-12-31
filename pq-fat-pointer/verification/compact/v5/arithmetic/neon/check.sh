#!/usr/bin/env bash
# As in RustField/check.sh, with its output folder on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
crates=$(realpath "$1")
sysroot=$(realpath "$3/sysroot")
mkdir -- "$2"
cd "$2"
mkdir field
cp "$crates/verifier/src/field.rs" verifier_field.rs
cp "$crates/prover/primitives/src/field/"{gf2_64,gf2_64x3,neon}.rs field/
sha256sum -c <<'END'
bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  verifier_field.rs
e6933d165246dff89eae27282664843747e0b87fcd38a83e0661c5589bc6fe88  field/gf2_64.rs
0aa9dcbef8b17a7c25bdd073dd4749d76e2585f0d88db50950465e503b2cdcef  field/gf2_64x3.rs
eb318534620fc505101fc2be3c757d63915e4868da113080bb40bf40287d0cc2  field/neon.rs
END
cp "$src/lib.rs" .
cp -R "$src/RustNeon" .
charon rustc --sysroot "$sysroot" --preset=aeneas --start-from crate::mul \
  --start-from crate::field::gf2_64x3::mul4 --dest-file rust_neon.llbc -- \
  --crate-type lib --crate-name rust_neon --edition 2024 --target aarch64-apple-darwin \
  -C target-cpu=apple-m1 -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustNeon -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -dest . rust_neon.llbc
cmp Types.lean RustNeon/Types.lean
cmp Funs.lean RustNeon/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in TypesExternal Types FunsExternal Funs Reduction Bridge Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustNeon/$f.olean" "RustNeon/$f.lean"
done
leanchecker -v RustNeon
leanchecker --fresh -v RustNeon.Audit
