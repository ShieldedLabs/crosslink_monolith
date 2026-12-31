#!/usr/bin/env bash
# Existing check outputs in order: scalar wide host neon ymm xmm mixed.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
dest=$1
shift
mkdir -- "$dest"
for output in "$@"; do
  cp -R "$output"/Rust*/ "$dest/"
done
cp -R "$src"/{RustField,RustMixed,Bundle.lean} "$dest/"
cd "$dest"
export LEAN_PATH="$PWD:$LEAN_PATH"
modules=(RustField/Assoc RustField/Unit RustField/Bound RustField/EqTable RustField/EqPacked RustMixed/Merge Bundle)
for mod in "${modules[@]}"; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "$mod.olean" "$mod.lean"
done
leanchecker -v "${modules[@]//\//.}"
leanchecker --fresh -v Bundle
