#!/usr/bin/env bash
# LEAN_PATH supplies the checked StackTape and native arithmetic modules.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
top=$(realpath "$1")
mkdir -- "$2"
(cd "$top" && sha256sum --quiet -c "$src/inputs.sha256")
cd "$2"
python3 -B "$src/project.py" "$top"
cp "$src/ops.rs" .
mkdir GkrTape generated generated_tape
cp "$src"/GkrTape/*.lean GkrTape/
charon rustc --sysroot default --preset=aeneas --start-from crate::read_layer \
  --opaque crate::ops --include crate::ops::E --dest-file layer.llbc -- \
  --crate-type lib --crate-name rust_gkr_layer --edition 2024 --target x86_64-unknown-linux-gnu \
  -C opt-level=3 -C overflow-checks=yes src.rs
cp layer.llbc gkr_tape.llbc
for ns in RustGkrLayer RustGkrTape; do
    if [[ $ns == RustGkrLayer ]]; then
        name=layer
        dir=generated
    else
        name=gkr_tape
        dir=generated_tape
    fi
    aeneas -backend lean -namespace "$ns" -loops-to-rec -warnings-as-errors \
        -abort-on-error -no-progress-bar -split-files -dest "$dir" "$name.llbc"
done
for file in Types.lean Funs.lean; do
    sed 's/import Layer\./import GkrLayer./' "generated/$file" | cmp - "$src/GkrLayer/$file"
    cmp "GkrTape/$file" "generated_tape/$file"
    sed -e 's/^public import Layer\./public import GkrTape./' \
        -e 's/^namespace RustGkrLayer$/namespace RustGkrTape/' \
        -e 's/^end RustGkrLayer$/end RustGkrTape/' "generated/$file" |
        cmp - "generated_tape/$file"
done
export LEAN_PATH="$PWD:$LEAN_PATH"
for mod in TypesExternal Types FunsExternal Funs Physical Plan Reference Audit; do
    echo "Building GkrTape.$mod"
    lean -j1 -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -M 6200 \
        -o "GkrTape/$mod.olean" "GkrTape/$mod.lean"
done
leanchecker -v GkrTape
leanchecker --fresh -v GkrTape.Audit
