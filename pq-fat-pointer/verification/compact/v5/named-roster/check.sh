#!/usr/bin/env bash
# Rebuild and replay the named-roster proofs in a clean project.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mode=stock
if [[ ${1:-} == --leap ]]; then
    mode=leap
    shift
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo 'usage: bash check.sh [--leap] NEW_ABSOLUTE_DIRECTORY' >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$here/../../../../formal/lean-toolchain")
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
export LEAN_NUM_THREADS=4 RUST_MIN_STACK=8388608
ulimit -c 0
python3 "$here/extract.py" "$work/extraction"
python3 "$here/assemble.py" "$work/formal"
cd "$work/formal"
find . -path './.lake' -prune -o -name '*.lean' -type f -print0 |
    sort -z | xargs -0 sha256sum > "$work/model.sha256"

stock_bin=$(dirname "$(elan which lean)")
export PATH="$stock_bin:$PATH"
if [[ $mode == leap ]]; then
    export LEAP_HOME="$work/leap-cache"
    leap_tool=${LEAP_TOOL:-leap}
    "$leap_tool" build --offline -j4 NamedRoster | tee "$work/build.log"
    "$leap_tool" --offline lean NamedRosterAudit.lean | tee "$work/audit.log"
else
    test ! -e .lake/build
    "$stock_bin/lake" --no-cache build NamedRoster | tee "$work/build.log"
    export LEAN_PATH
    LEAN_PATH=$("$stock_bin/lake" env printenv LEAN_PATH)
    if [[ $LEAN_PATH == *'/.lake/leap/'* || -e .lake/leap ]]; then
        echo 'unexpected Leap artifacts in stock replay' >&2
        exit 1
    fi
    "$stock_bin/lean" -t0 -o .lake/build/lib/lean/NamedRosterAudit.olean NamedRosterAudit.lean |
        tee "$work/audit.log"
    "$stock_bin/leanchecker" --fresh -v NamedRosterAudit 2>&1 | tee "$work/replay.log"
    grep -Fxq 'replaying NamedRosterAudit with --fresh' "$work/replay.log"
fi
sha256sum --quiet -c "$work/model.sha256"
