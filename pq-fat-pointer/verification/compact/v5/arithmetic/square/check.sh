#!/usr/bin/env bash
# Run with LEAN_PATH containing Aeneas, FlatProtocol, RustField.Unit and dependencies.
# Prepend the pinned Charon and Aeneas binaries to PATH and set RUSTUP_HOME.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
field=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp "$field" field.rs
echo 'bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  field.rs' | sha256sum -c -
cp "$src/lib.rs" .
cp -R "$src/RustSquare" .
charon rustc --sysroot default --preset=aeneas --start-from crate::square \
  --dest-file rust_square.llbc -- --crate-type lib --crate-name rust_square --edition 2024 \
  --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustSquare -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -dest . rust_square.llbc
cmp Types.lean RustSquare/Types.lean
cmp Funs.lean RustSquare/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types Funs Spread Diagonal Bridge Audit; do
  echo "$f"
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustSquare/$f.olean" "RustSquare/$f.lean"
done
leanchecker -v RustSquare
leanchecker --fresh -v RustSquare.Audit
