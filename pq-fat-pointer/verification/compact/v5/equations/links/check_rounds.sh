#!/usr/bin/env bash
# LEAN_PATH supplies checked Dot.Bridge, Eq.Weights, GkrTape.Physical and their dependencies.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 -B "$src/project.py" "$top"
cp "$src/ops.rs" .
mkdir LinksTape generated
cp "$src"/LinksTape/*.lean LinksTape/
charon rustc --sysroot default --preset=aeneas --start-from crate::verify_dot \
  --opaque crate::ops --include crate::ops::E --include crate::ops::VerifierError \
  --dest-file links.llbc -- --crate-type lib --crate-name rust_links_tape --edition 2024 \
  --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustLinksTape -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated links.llbc
for name in Types Funs; do
  sed 's/^public import Links\./public import LinksTape./' "generated/$name.lean" | \
    cmp - "LinksTape/$name.lean"
done
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Read Reverse Fold Delayed RoundsAudit; do
    echo "Building LinksTape.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "LinksTape/$mod.olean" "LinksTape/$mod.lean"
done
leanchecker -v LinksTape
leanchecker --fresh -v LinksTape.RoundsAudit
