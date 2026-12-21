#!/usr/bin/env bash
# Check only newly built project artifacts. External pinned packages are shared.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mode=official
if [[ ${1:-} == --leap ]]; then
    mode=leap
    shift
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash kernel.sh [--leap] NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$here/../../formal/lean-toolchain")
export LEAN_NUM_THREADS=5 RUST_MIN_STACK=8388608 LAKE_ARTIFACT_CACHE=false
export LAKE_CACHE_DIR="$work/cache"
ulimit -c 0
python3 "$here/translate.py" "$work/extraction"
python3 "$here/project.py" "$work/formal"
cd "$work/formal"
if [[ $mode == leap ]]; then
    leap build --offline -j5 CompactLengths | tee "$work/build.log"
    exec leap --offline lean CompactAudit.lean
fi

bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH"
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build CompactLengths | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
# Put the actual olean roots first. The source directory also contains Pilot/.
LEAN_PATH="$(cat lean.path):$PWD"
if [[ $LEAN_PATH == *"/.lake/leap/"* || -e .lake/leap ]]; then
    echo "unexpected Leap artifacts" >&2
    exit 1
fi
for source in "$here"/*.lean; do
    name=$(basename "$source" .lean)
    cmp "$source" "$name.lean"
    if [[ $name != CompactAudit && $name != *Cases ]]; then
        test -s ".lake/build/lib/lean/$name.olean"
    fi
done
"$bin/lean" -t0 -o CompactAudit.olean CompactAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v CompactAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying CompactAudit with --fresh' "$work/replay.log"
for source in *.lean; do
    if [[ -f "$here/$source" ]]; then cmp "$source" "$here/$source"; fi
done
echo "Fresh stock Lean check and replay completed."
