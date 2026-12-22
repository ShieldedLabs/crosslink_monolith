#!/usr/bin/env bash
set -euo pipefail
src=$(dirname "$(realpath "$0")")
verifier=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp "$verifier"/{multilinear,field}.rs .
sha256sum -c <<'END'
41f03e700c026e1893aa6ba681053ac8d5dab8df67647d10aecb78d652e04bcc  multilinear.rs
bb8c840cf2df91a749200678ebbcc495dc735fb4bac64be4176fd00cadb3cae6  field.rs
END
cp "$src/lib.rs" .
cat "$src/suffix.rs" >>multilinear.rs
cp -R "$src/RustScaler" .
charon rustc --sysroot default --preset=aeneas \
  --start-from crate::multilinear::scale_once \
  --opaque "crate::field::_::new" --opaque "crate::field::_::mul" \
  --dest-file rust_scaler.llbc -- --crate-type lib --crate-name rust_scaler --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes lib.rs
aeneas -backend lean -split-files -namespace RustScaler -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -dest . rust_scaler.llbc
cmp Types.lean RustScaler/Types.lean
cmp Funs.lean RustScaler/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Bridge Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustScaler/$f.olean" "RustScaler/$f.lean"
done
leanchecker -v RustScaler
leanchecker --fresh -v RustScaler.Audit
