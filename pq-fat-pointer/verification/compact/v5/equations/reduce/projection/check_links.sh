#!/usr/bin/env bash
# Regenerate the Rust link controller and worker projections for the full audit.
set -euo pipefail
source_dir=$(dirname "$(realpath "$0")")
links=$(realpath "$source_dir/../../links")
root=$(realpath "$1")
mkdir -- "$2"
work=$(realpath "$2")
export V5_PROJECTION_ONLY=1
bash "$links/check_rounds.sh" "$root" "$work/rounds"
bash "$links/check_outer.sh" "$root" "$work/entry"
for component in eval call path quad chain digits digest outer; do
    bash "$links/wiring/$component/check.sh" "$root" "$work/$component"
done
