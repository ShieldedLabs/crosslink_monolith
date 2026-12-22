#!/usr/bin/env bash
# LEAN_PATH supplies the checked Stack arithmetic and native v5 transcript.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 -B "$src/project.py" "$top"
cp "$src/ops.rs" .
mkdir StackTape generated generated_tape
cp "$src"/StackTape/*.lean StackTape/
charon rustc --sysroot default --preset=aeneas --start-from crate::read_sumcheck \
  --opaque crate::ops --include crate::ops::E --dest-file stack.llbc -- \
  --crate-type lib --crate-name rust_stack_intro --edition 2024 --target x86_64-unknown-linux-gnu \
  -C opt-level=3 -C overflow-checks=yes src.rs
cp stack.llbc stack_tape.llbc
for ns in RustStackIntro RustStackTape; do
    if [[ $ns == RustStackIntro ]]; then
        name=stack
        dir=generated
    else
        name=stack_tape
        dir=generated_tape
    fi
    aeneas -backend lean -namespace "$ns" -loops-to-rec -warnings-as-errors \
        -abort-on-error -no-progress-bar -split-files -dest "$dir" "$name.llbc"
done
for file in Types.lean Funs.lean; do
    cmp "$src/Stack/$file" "generated/$file"
    cmp "StackTape/$file" "generated_tape/$file"
    sed -e 's/^public import Stack\./public import StackTape./' \
        -e 's/^namespace RustStackIntro$/namespace RustStackTape/' \
        -e 's/^end RustStackIntro$/end RustStackTape/' "generated/$file" |
        cmp - "generated_tape/$file"
done
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Shape Message Selector Rounds Lockstep Agreement Exit Run Audit; do
    echo "Building StackTape.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "StackTape/$mod.olean" "StackTape/$mod.lean"
done
leanchecker -v StackTape
leanchecker --fresh -v StackTape.Audit
