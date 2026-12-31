#!/usr/bin/env bash
# Run with LEAN_PATH containing Aeneas and the compiled FlatProtocol module.
# Prepend the pinned Charon and Aeneas binaries to PATH and set RUSTUP_HOME.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
field=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp "$field" field.rs
echo 'bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  field.rs' | sha256sum -c -
cp "$src/lib.rs" .
cp -R "$src/RustField" .
charon rustc --sysroot default --preset=aeneas --start-from crate::add --start-from crate::mul \
  --dest-file rust_field.llbc -- --crate-type lib --crate-name rust_field --edition 2024 \
  --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustField -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -dest . rust_field.llbc
cmp Types.lean RustField/Types.lean
cmp Funs.lean RustField/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Base ScalarBridge Kmul Extension Masked Class Low Carryless Reduce BaseCorrect Equations Audit; do
  echo "$f"
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustField/$f.olean" "RustField/$f.lean"
done
leanchecker -v RustField
leanchecker --fresh -v RustField.Audit
