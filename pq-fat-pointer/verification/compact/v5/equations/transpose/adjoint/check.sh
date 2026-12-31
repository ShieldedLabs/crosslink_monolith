#!/usr/bin/env bash
# Run with LEAN_PATH containing RustField.EqTable, FlatProtocol and dependencies.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp "$src"/{reference.rs,symbolic.rs} .
cp -R "$src/FlatTranspose" .
python3 "$src/extract.py" "$root" .
sha256sum -c "$src/source.sha256"
rustc --edition=2024 -C overflow-checks=yes -D warnings symbolic.rs
./symbolic > Trace.lean
cmp Trace.lean FlatTranspose/Trace.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Scatter Step Tape Projection Trace Concrete Wiring Scalar Audit; do
  echo "$f"
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "FlatTranspose/$f.olean" "FlatTranspose/$f.lean"
done
leanchecker -v FlatTranspose
leanchecker --fresh -v FlatTranspose.Audit
