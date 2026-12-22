#!/usr/bin/env bash
# Verify the source pins, regenerate the projection and model, and compare
# official Lean and Rust results. Run this after optional Leap development.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
check_sources() {
    (cd "$here" && sha256sum --quiet -c source.sha256)
    (cd "$here/../.." && sha256sum --quiet -c "$here/inputs.sha256")
}
check_sources
mkdir -- "$1"
work=$(realpath "$1")
python3 -B "$here/project.py" "$work/extract"
cmp "$work/extract/projection.json" "$here/projection.json"
bash "$here/cases.sh" "$work"
bash "$here/kernel.sh" "$work/stock"
cmp "$here/declarations.txt" "$work/stock/audit.log"
cmp "$work/rust.tsv" "$work/stock/lean.tsv"
(cd "$work" && sha256sum --quiet -c "$here/cases.sha256")
check_sources
echo "Flat chain model checked. 303 row outputs matched. No GPU or fallback path ran."
