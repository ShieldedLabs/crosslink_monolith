#!/usr/bin/env bash
# PathStep.Path must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/QuadStep" "$src/PlanCost" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
46ca6018b319f0b66ca978b5faa8af3d7627b619116867884b22a106322b7e5c  src.rs
END
charon rustc --sysroot default --preset=aeneas --start-from crate::root --dest-file quad_step.llbc -- --crate-type lib --crate-name quad_step --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace QuadStep -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . quad_step.llbc
cmp Types.lean QuadStep/Types.lean
cmp Funs.lean QuadStep/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Base Quad; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "PlanCost/$f.olean" "PlanCost/$f.lean"
done
for f in Types Funs Base Child Children Parent Parents Level Correct Addresses Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "QuadStep/$f.olean" "QuadStep/$f.lean"
done
leanchecker -v PlanCost QuadStep
leanchecker --fresh -v QuadStep.Audit
