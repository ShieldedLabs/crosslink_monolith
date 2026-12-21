#!/usr/bin/env bash
# Reproduce the archived v4 experiment. No v5 evidence is inferred here.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* ]]; then
  echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [V4_PUBLIC_FIXTURES]" >&2
  exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
(cd "$here" && sha256sum --quiet -c source.sha256)
(cd "$here/../.." && sha256sum --quiet -c "$here/inputs.sha256")
bash "$here/kernel.sh" "$work/checked"
cmp "$work/checked/audit.log" "$here/declarations.txt"
if [[ $# == 2 ]]; then
  fixtures=$(realpath -e "$2")
else
  fixtures="$work/fixtures"
  bash "$here/../protocol/issued-only/native.sh" "$fixtures"
fi
bash "$here/cases/native.sh" "$work/native"
(
    ulimit -c 0
    ulimit -v 8388608
    python3 -B "$here/cases/compare.py" "$work/native/target/release/compact" "$fixtures" "$work/cases"
    cmp "$work/cases/agreement.tsv" "$here/cases/agreement.tsv"
)
cd "$work/checked/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
export LEAN_PATH
LEAN_PATH=$(<lean.path)
cp "$here/cases/DriverCases.lean" .
"$(elan which lean)" -s 1048576 --run DriverCases.lean mixed "$work/cases/public/s1" full \
  | tee "$work/mixed.tsv"
cmp "$work/mixed.tsv" "$here/cases/mixed.tsv"
echo 'Compact v4 driver checks passed.'
