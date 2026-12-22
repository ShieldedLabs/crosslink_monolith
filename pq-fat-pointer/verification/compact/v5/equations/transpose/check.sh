#!/usr/bin/env bash
# Use the pinned native tools and stock arithmetic proof paths.
set -euo pipefail
src=$(dirname "$(realpath "$0")")
root=$(realpath "$1")
mkdir -- "$2"
out=$(realpath "$2")
bash "$src/adjoint/check.sh" "$root" "$out/adjoint"
bash "$src/gate/check.sh" "$out/adjoint" "$out/gate"
bash "$src/forward/check.sh" "$out/gate" "$out/forward"
bash "$src/native/check.sh" "$root" "$src/adjoint" "$out/forward" "$out/native"
