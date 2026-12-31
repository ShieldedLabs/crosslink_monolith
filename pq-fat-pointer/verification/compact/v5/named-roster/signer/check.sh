#!/usr/bin/env bash
set -euo pipefail
here=$(realpath "$(dirname "$0")")
if [[ $# != 3 || $3 != /* || $3 == *:* ]]; then
    echo 'usage: bash check.sh HISTORICAL_CHECKOUT HISTORICAL_FULL_STOCK_OUTPUT NEW_ABSOLUTE_DIRECTORY' >&2
    exit 2
fi
old=$(realpath "$1")
pin=c2d25e89b92d6e9e8049e7ff7737c23b824c9dc5
test "$(git -C "$old" rev-parse HEAD)" = "$pin"
git -C "$old" diff --exit-code "$pin" -- pq-fat-pointer
stock=$(realpath "$2")
grep -Fxq 'replaying FullAudit with --fresh' "$stock/replay.log"
test ! -e "$stock/formal/.lake/leap"
(cd "$stock/formal" && sha256sum --quiet -c "$stock/model.sha256")

mkdir -- "$3"
work=$(realpath "$3")
python3 "$here/extract.py" "$old/pq-fat-pointer" "$work" | tee "$work/extraction.log"
cp "$here"/{NamedWorkerFlow,NamedWorkerPlan,NamedWorkerName,NamedWorkerRel,NamedWorkerReference,NamedWorkerAudit}.lean "$work/"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH LEAN_NUM_THREADS=4 LAKE_ARTIFACT_CACHE=false
ELAN_TOOLCHAIN=$(<"$stock/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
deps=$(cd "$stock/formal" && "$bin/lake" env printenv LEAN_PATH)
if [[ "$deps" == *'/.lake/leap/'* ]]; then
    echo 'unexpected Leap artifacts' >&2
    exit 1
fi
export LEAN_PATH="$work:$deps"
cd "$work"
for unit in NamedWorker NamedWorkerFlow NamedWorkerPlan NamedWorkerName NamedWorkerRel NamedWorkerReference NamedWorkerAudit; do
    "$bin/lean" -t0 -DautoImplicit=false -o "$unit.olean" "$unit.lean"
done | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v NamedWorkerAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying NamedWorkerAudit with --fresh' "$work/replay.log"
