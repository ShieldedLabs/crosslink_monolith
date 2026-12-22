#!/usr/bin/env bash
# LinkParallel.Checked must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/RustSignature" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
500c9907897c9d8bbbbc17eccbbdba460b7bcdf7b27d56888e0ac2d3dd555a4e  src.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::root --opaque "crate::_::quad" --opaque "crate::_::chains" --opaque crate::crosslink_lean::digits --dest-file rust_signature.llbc -- --crate-type lib --crate-name rust_signature --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustSignature -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . rust_signature.llbc
cmp Types.lean RustSignature/Types.lean
cmp Funs.lean RustSignature/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Types FunsExternal Funs Path Flow Fill Slice Front Address Roots Forest Upper Messages Levels Finish Signature Native Parallel Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "RustSignature/$f.olean" "RustSignature/$f.lean"
done
leanchecker -v RustSignature
leanchecker --fresh -v RustSignature.Audit
