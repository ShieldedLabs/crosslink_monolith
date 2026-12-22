#!/usr/bin/env bash
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
project=$(realpath "$2")
base=$(realpath "$3")
mkdir -- "$4"
cd "$4"
cp -R "$base/FlatTranspose" .
cp -R "$src/FlatTranspose" .
cp "$src/controller_check.rs" .
python3 "$project/extract.py" "$root" .
python3 "$src/controller.py" "$root" "$project" .
sha256sum -c "$project/source.sha256"
sha256sum -c "$src/controller.sha256"
rustc --edition=2024 -C overflow-checks=yes -D warnings full.rs
./full
export LEAN_PATH="$PWD:$LEAN_PATH"
mods=(NativeBase Blocks Packed NativeAudit)
for f in "${mods[@]}"; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "FlatTranspose/$f.olean" "FlatTranspose/$f.lean"
done
leanchecker -v "${mods[@]/#/FlatTranspose.}"
leanchecker --fresh -v FlatTranspose.NativeAudit
