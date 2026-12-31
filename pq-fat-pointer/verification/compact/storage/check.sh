#!/usr/bin/env bash
# One release proof from a fresh v5 workspace. Only the development mode uses Leap.
set -euo pipefail
if [[ $# -lt 1 || $# -gt 2 || $1 != /* || $1 == *:* || ${2:-stock} != @(stock|leap) ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [stock|leap]" >&2
    exit 2
fi
here=$(realpath "$(dirname "$0")")
top=$(realpath "$here/../../..")
mkdir -- "$1"
work=$(realpath "$1")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_NUM_THREADS=4 LAKE_CACHE_DIR="$work/cache"
export LAKE_ARTIFACT_CACHE=false
ELAN_TOOLCHAIN=$(<"$top/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH"
ulimit -c 0
(cd "$top" && sha256sum --quiet -c "$here/inputs.sha256")
python3 -B "$here/../v5/workspace.py" "$work/formal"
cd "$work/formal"
# Use the widened v5 types even for algebra independent of stake width.
grep -Fq 'def maxStake : ℕ := 2 ^ 64 - 1' FatPointer.lean
deps=(LinkSumcheck Wiring LinkSecurity Terminal PackedIO Buckets FatPointer Blake3
    Compression LinearWires HashRounds HashSelector HashLayers FieldWires)
for name in "${deps[@]}" Projected ProjectedChecks; do
    if [[ $name == Projected* ]]; then
        cp "$here/$name.lean" .
    elif [[ -f $name.lean ]]; then
        if [[ $name != FatPointer ]]; then cmp "$top/formal/$name.lean" "$name.lean"; fi
    else
        cp "$top/formal/$name.lean" .
    fi
    if ! grep -Fxq "name = \"$name\"" lakefile.toml; then
        printf '\n[[lean_lib]]\nname = "%s"\n' "$name" >> lakefile.toml
    fi
done
cp "$here/ProjectedAudit.lean" .
sha256sum *.lean lakefile.toml lake-manifest.json lean-toolchain > "$work/model.sha256"
if [[ ${2:-stock} == leap ]]; then
    leap build --offline -j4 ProjectedChecks
    exec leap --offline lean ProjectedAudit.lean
fi
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build ProjectedChecks | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > "$work/lean.path"
mkdir "$work/audit"
export LEAN_PATH="$work/audit:$(cat "$work/lean.path")"
[[ $LEAN_PATH != *"/.lake/leap/"* && ! -e .lake/leap ]]
for name in "${deps[@]}" Projected ProjectedChecks; do
    test -s ".lake/build/lib/lean/$name.olean"
done
"$bin/lean" -t0 -o "$work/audit/ProjectedAudit.olean" ProjectedAudit.lean | tee "$work/audit.log"
cmp "$here/declarations.txt" "$work/audit.log"
"$bin/leanchecker" --fresh -v ProjectedAudit 2>&1 | tee "$work/replay.log"
grep -Fxq "replaying ProjectedAudit with --fresh" "$work/replay.log"
"$bin/leanchecker" -v "${deps[@]}" Projected ProjectedChecks 2>&1 | tee "$work/modules.log"
for name in "${deps[@]}" Projected ProjectedChecks; do
    grep -Fxq "replaying $name" "$work/modules.log"
done
sha256sum --quiet -c "$work/model.sha256"
(cd "$top" && sha256sum --quiet -c "$here/inputs.sha256")
echo 'Projected storage model, independent kernel checks and known answers passed.'
