#!/usr/bin/env bash
# LEAN_PATH supplies LinksTape.Delayed, RustLayout.Getters, RustSignature.Native and dependencies.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/outer.sha256")
cd "$2"
python3 -B "$src/outer_project.py" "$top"
cp "$src/outer_ops.rs" ops.rs
mkdir LinksOuter generated
cp "$src"/LinksOuter/*.lean LinksOuter/
charon rustc --sysroot default --preset=aeneas --start-from crate::verify \
  --opaque crate::ops --include crate::ops::VerifierError \
  --dest-file links_outer.llbc -- --crate-type lib --crate-name rust_links_outer --edition 2024 \
  --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustLinksOuter -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated links_outer.llbc
cmp generated/Types.lean LinksOuter/Types.lean
sed '/^namespace RustLinksOuter$/a variable [Reader]' generated/Funs.lean | cmp - LinksOuter/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Handoff Checked Audit; do
    echo "Building LinksOuter.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "LinksOuter/$mod.olean" "LinksOuter/$mod.lean"
done
leanchecker -v LinksOuter
leanchecker --fresh -v LinksOuter.Audit
