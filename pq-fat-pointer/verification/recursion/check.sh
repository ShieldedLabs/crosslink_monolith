#!/usr/bin/env bash
# Full local replay. Scratch directories must be new. No result cache from
# project code or from Leap is part of either official Lean build.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
  echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY" >&2
  exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
cd "$here"
python3 -B evidence.py
python3 -B host/project.py "$work/translated"
# These checks use distinct workspaces. Join every child before reporting
# any failure so no compiler or prover is left running after this command.
declare -A pid
bash cases.sh "$work/rust" > "$work/rust.log" 2>&1 &
pid[rust]=$!
bash kernel.sh "$work/host" stock host > "$work/host.log" 2>&1 &
pid[host]=$!
bash kernel.sh "$work/model" stock model > "$work/model.log" 2>&1 &
pid[model]=$!
failed=0
for name in model host rust; do
  if ! wait "${pid[$name]}"; then
    echo "Failed $name replay" >&2
    tail -30 "$work/$name.log" >&2
    failed=1
  else
    echo "Completed $name replay"
  fi
done
test "$failed" = 0
cmp host/declarations.txt "$work/host/audit.log"
cmp declarations.txt "$work/model/audit.log"
bash kernel.sh "$work/full" stock full > "$work/full.log" 2>&1 || { tail -30 "$work/full.log" >&2; exit 1; }
cmp full/declarations.txt "$work/full/audit.log"
bash compare.sh "$work/model" "$work/rust/cases" "$work/checked"
python3 -B evidence.py
echo "Recursive model, full parent arithmetic and layout, fresh kernel replays and agreement checks passed."
