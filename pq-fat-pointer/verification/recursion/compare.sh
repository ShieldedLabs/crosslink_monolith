#!/usr/bin/env bash
# Recheck the recorded data using the stock toolchain and the model just built.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 3 || $3 != /* || $3 == *:* ]]; then
  echo "usage: bash compare.sh STOCK_DIRECTORY CASES_DIRECTORY NEW_ABSOLUTE_DIRECTORY" >&2
  exit 2
fi
stock=$(realpath "$1")
cases=$(realpath "$2")
mkdir -- "$3"
work=$(realpath "$3")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
cd "$stock/formal"
test ! -e .lake/leap
cmp "$stock/audit.log" "$here/declarations.txt"
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
LEAN_PATH="$stock/audit:$(cat "$stock/lean.path")"
[[ $LEAN_PATH != *"/.lake/leap/"* ]]
export LEAN_ABORT_ON_PANIC=1 LEAN_NUM_THREADS=5
ulimit -s 65536
ulimit -c 0
# A false-positive check must not pass on a different error or a crash.
# Change only the low byte of the counter in a scratch copy of the first call.
mkdir "$work/control"
cp "$cases"/{shapes.tsv,profiles.tsv,trees.tsv,a1-0.paths,a1-0.calls,a1-0.checks} "$work/control/"
python3 -B - "$work/control/a1-0.calls" <<'PY'
from pathlib import Path
import sys
path = Path(sys.argv[1])
data = bytearray(path.read_bytes())
if data[96] != 0:
    raise ValueError("Unexpected counter in the control")
data[96] = 1
path.write_bytes(data)
PY
if "$bin/lean" --run "$here/RecCases.lean" "$work/control" > "$work/control.log" 2>&1; then
  echo "The checker accepted an incorrect counter" >&2
  exit 1
else
  test "$?" = 1
fi
grep -Fxq 'uncaught exception: wire 0 12' "$work/control.log"
echo "Negative control rejected at call 0, column 12"
"$bin/lean" --run "$here/RecCases.lean" "$cases" 2>&1 | tee "$work/agreement.txt"
cmp "$here/agreement.txt" "$work/agreement.txt"
