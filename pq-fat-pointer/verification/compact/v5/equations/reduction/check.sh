#!/usr/bin/env bash
# LEAN_PATH must contain the checked RustField and RustWide outputs and FlatProtocol.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
cd "$2"
sha256sum --quiet -c <(sed "s|  native-blake3/|  $top/native-blake3/|" "$src/inputs.sha256")
python3 "$src/project.py" "$top"
cp "$src/ops.rs" .
cp -R "$src/Reduction" .
mkdir generated
charon rustc --sysroot default --preset=aeneas --start-from crate::reduce_round   --start-from crate::reduce_new --opaque crate::ops --dest-file reduction.llbc --   --crate-type lib --crate-name rust_reduction --edition 2024 --target x86_64-unknown-linux-gnu   -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustReduction -loops-to-rec -warnings-as-errors   -abort-on-error -no-progress-bar -split-files -dest generated reduction.llbc
cmp generated/Types.lean Reduction/Types.lean
cmp generated/Funs.lean Reduction/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Round Weights Audit; do
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false         -o "Reduction/$mod.olean" "Reduction/$mod.lean"
done
leanchecker -v Reduction
leanchecker --fresh -v Reduction.Audit
