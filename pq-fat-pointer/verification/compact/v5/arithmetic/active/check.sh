#!/usr/bin/env bash
# With the bundle output folder on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
engine=$(realpath "$1")
crates="$engine/upstream/crates"
mkdir -- "$2"
cd "$2"
mkdir field
cp "$crates/verifier/src/field.rs" verifier_field.rs
cp "$crates/prover/primitives/src/field/"{gf2_64,gf2_64x3,neon}.rs field/
cp "$src/prefix.rs" lib.rs
sed -n '/^fn active_weight(/,/^}$/p' "$engine/src/flat/mod.rs" >>lib.rs
sha256sum -c <<'END'
96f5e4217d1774ca5151c219d315c4c5eb400f8bff8279451dc957364beb50d4  lib.rs
bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  verifier_field.rs
e6933d165246dff89eae27282664843747e0b87fcd38a83e0661c5589bc6fe88  field/gf2_64.rs
0aa9dcbef8b17a7c25bdd073dd4749d76e2585f0d88db50950465e503b2cdcef  field/gf2_64x3.rs
eb318534620fc505101fc2be3c757d63915e4868da113080bb40bf40287d0cc2  field/neon.rs
END
cp -R "$src/RustActive" .
cat lib.rs "$src/reference.rs" >test.rs
rustc -C opt-level=3 -C target-cpu=native --edition 2024 test.rs -o test
./test
charon rustc --sysroot default --preset=aeneas \
  --start-from crate::active_weight \
  --opaque "crate::field::gf2_64x3::_::mul" \
  --dest-file rust_active.llbc -- --crate-type lib --crate-name rust_active --edition 2024 \
  --target x86_64-unknown-linux-gnu -C target-cpu=x86-64-v3 -C target-feature=+pclmulqdq,+vpclmulqdq \
  -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustActive -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -dest . rust_active.llbc
cmp Types.lean RustActive/Types.lean
cmp Funs.lean RustActive/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Prefix Scan Bridge Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustActive/$f.olean" "RustActive/$f.lean"
done
leanchecker -v RustActive
leanchecker --fresh -v RustActive.Audit
