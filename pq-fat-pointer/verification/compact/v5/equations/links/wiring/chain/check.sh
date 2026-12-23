#!/usr/bin/env bash
# QuadStep.Addresses and PathStep.Addresses must be on LEAN_PATH.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
cd "$2"
cp -R "$src/ChainStep" "$src/PlanCalls" .
python3 "$src/project.py" "$root"
sha256sum -c <<'END'
77db5c5e1adcbde16b98c9a0f88c7506c645a67162749fab5f8710644e72ca0e  src.rs
91ebeb7d6f7e14c0aa55e3cd2c311df4d2732e39713b1613de319398652f39b9  signature.fragment
END
charon rustc --sysroot default --preset=aeneas --start-from crate::root --dest-file chain_step.llbc -- --crate-type lib --crate-name chain_step --edition 2024 --target x86_64-unknown-linux-gnu -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace ChainStep -loops-to-rec -warnings-as-errors -abort-on-error -no-progress-bar -split-files -dest . chain_step.llbc
cmp Types.lean ChainStep/Types.lean
cmp Funs.lean ChainStep/Funs.lean
if [[ ${V5_PROJECTION_ONLY:-0} == 1 ]]; then exit 0; fi
export LEAN_PATH="$PWD:$LEAN_PATH"
for f in Signature Counts Selected; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "PlanCalls/$f.olean" "PlanCalls/$f.lean"
done
for f in Types FunsExternal Funs Base Step Inner Chain Outer Correct Combine Layer Audit; do
  lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o "ChainStep/$f.olean" "ChainStep/$f.lean"
done
leanchecker -v PlanCalls ChainStep
leanchecker --fresh -v ChainStep.Audit
