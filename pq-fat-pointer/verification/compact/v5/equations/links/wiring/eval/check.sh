#!/usr/bin/env bash
# RustMixed.Merge, FlatTranspose.Scatter and WireGuard must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/Eval" .
cp "$src/ops.rs" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
785101040e8c7234902999b062cd9ede57d40c3a6360fbeac7d41e050b61ed6e  src.rs
014b0565cfd753e8a2177cbedbe1754beffa6534e7808dedc161c52976e72b4a  ops.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::apply_fix --start-from crate::apply_copy --start-from crate::apply_key --start-from crate::apply_zero --opaque crate::ops --include crate::ops::F64 --dest-file eval.llbc -- --crate-type lib --crate-name rust_eval --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustEval -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . eval.llbc
cmp Types.lean Eval/Types.lean
cmp Funs.lean Eval/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in TypesExternal Types FunsExternal Funs Guard Ledger Steps Key Schedule Kernels Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "Eval/$f.olean" "Eval/$f.lean"
done
leanchecker -v Eval
leanchecker --fresh -v Eval.Audit
