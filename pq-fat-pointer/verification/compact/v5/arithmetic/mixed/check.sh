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
cp -R "$src"/{RustMixed,RustArm} .
charon rustc --sysroot default --preset=aeneas --start-from crate::mixed \
  --dest-file rust_mixed.llbc -- --crate-type lib --crate-name rust_mixed --edition 2024 \
  --target x86_64-unknown-linux-gnu -C target-cpu=x86-64-v3 -C target-feature=+pclmulqdq,+vpclmulqdq \
  -C opt-level=3 -C overflow-checks=yes lib.rs
charon rustc --sysroot "$sysroot" --preset=aeneas --start-from crate::mixed \
  --start-from crate::wide --start-from crate::reduce --dest-file rust_arm.llbc -- \
  --crate-type lib --crate-name rust_arm --edition 2024 --target aarch64-apple-darwin \
  -C target-cpu=apple-m1 -C opt-level=3 -C overflow-checks=yes lib.rs
export LEAN_PATH="$PWD:$LEAN_PATH"
extract() {
  local model=$1 crate=$2
  mkdir "$crate"
  aeneas -backend lean -split-files -namespace "$model" -loops-to-rec -warnings-as-errors \
    -abort-on-error -no-progress-bar -dest "$crate" "$crate.llbc"
  for file in Types Funs; do cmp "$crate/$file.lean" "$model/$file.lean"; done
  for f in TypesExternal Types FunsExternal Funs Accum Bridge; do
    if [[ -e "$model/$f.lean" ]]; then
      lean -t0 -Dlinter.style.nameCheck=false -DautoImplicit=false -DrelaxedAutoImplicit=false -o "$model/$f.olean" "$model/$f.lean"
    fi
  done
}
extract RustMixed rust_mixed
extract RustArm rust_arm
lean -t0 -o RustMixed/Audit.olean RustMixed/Audit.lean
leanchecker -v RustMixed RustArm
leanchecker --fresh -v RustMixed.Audit
