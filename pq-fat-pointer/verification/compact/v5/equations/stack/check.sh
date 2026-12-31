#!/usr/bin/env bash
# LEAN_PATH contains the stock reduction, GKR layer, arithmetic and FlatProtocol.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 "$src/project.py" "$top"
cp "$src/ops.rs" .
cp -R "$src/Stack" .
mkdir generated
charon rustc --sysroot default --preset=aeneas --start-from crate::read_sumcheck \
  --opaque crate::ops --include crate::ops::E --dest-file stack.llbc -- \
  --crate-type lib --crate-name rust_stack_intro --edition 2024 --target x86_64-unknown-linux-gnu \
  -C opt-level=3 -C overflow-checks=yes src.rs
aeneas -backend lean -namespace RustStackIntro -loops-to-rec -warnings-as-errors \
  -abort-on-error -no-progress-bar -split-files -dest generated stack.llbc
cmp generated/Types.lean Stack/Types.lean
cmp generated/Funs.lean Stack/Funs.lean
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Selector Rounds Prefix Reference Agreement Compression Audit; do
    echo "Building Stack.$mod"
    lean -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "Stack/$mod.olean" "Stack/$mod.lean"
done
leanchecker -v Stack
leanchecker --fresh -v Stack.Audit
