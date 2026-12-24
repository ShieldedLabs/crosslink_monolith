#!/usr/bin/env bash
# Replay both generations of the flat verifier at the first-pass boundary.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mode=stock
if [[ ${1:-} == --leap ]]; then
    mode=leap
    shift
fi
if [[ $# != 2 || $2 != /* || $2 == *:* ]]; then
    echo 'usage: bash check.sh [--leap] HISTORICAL_CHECKOUT NEW_ABSOLUTE_DIRECTORY' >&2
    exit 2
fi
old=$(realpath "$1")
pin=c2d25e89b92d6e9e8049e7ff7737c23b824c9dc5
test "$(git -C "$old" rev-parse HEAD)" = "$pin"
git -C "$old" diff --exit-code "$pin" -- pq-fat-pointer >/dev/null
mkdir -- "$2"
work=$(realpath "$2")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<"$here/../../../../../formal/lean-toolchain")
export LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$work/cache"
export LEAN_NUM_THREADS=4 RUST_MIN_STACK=8388608
ulimit -c 0

python3 "$here/../extract.py" "$work/extraction" | tee "$work/extraction.log"
python3 "$here/check_sources.py" "$work/source-check" "$old" | tee "$work/source-check.log"
python3 "$old/pq-fat-pointer/verification/compact/v5/workspace.py" "$work/historical"
python3 "$here/../assemble.py" "$work/formal"
python3 "$here/relocate.py" "$work/formal" "$work/historical"
for pair in "equations RustEquations" "entry RustEntry" "exit RustExit"; do
    read -r phase model <<< "$pair"
    cp -R "$here/$model" "$work/formal/"
    cp "$work/source-check/$phase/$model/"{Types,Funs}.lean "$work/formal/$model/"
done
cp "$here"/{FirstPassBridge,FirstPassAudit,NativeSolverEntry,PublicVerifier,ReleaseSuffix,NamedPrefix}.lean "$work/formal/"
cd "$work/formal"
cat >>lakefile.toml <<'CONFIG'

[[lean_lib]]
name = "FirstPassBridge"

[[lean_lib]]
name = "RustEquations"
globs = ["RustEquations.+"]

[[lean_lib]]
name = "RustEntry"
globs = ["RustEntry.+"]

[[lean_lib]]
name = "NativeSolverEntry"

[[lean_lib]]
name = "PublicVerifier"

[[lean_lib]]
name = "RustExit"
globs = ["RustExit.+"]

[[lean_lib]]
name = "ReleaseSuffix"

[[lean_lib]]
name = "NamedPrefix"
CONFIG
find . -path './.lake' -prune -o -name '*.lean' -type f -print0 |
    sort -z | xargs -0 sha256sum > "$work/model.sha256"
stock_bin=$(dirname "$(elan which lean)")
export PATH="$stock_bin:$PATH"
if [[ $mode == leap ]]; then
    export LEAP_HOME="$work/leap-cache"
    leap_tool=${LEAP_TOOL:-leap}
    "$leap_tool" build --offline -j4 NamedPrefix | tee "$work/build.log"
    "$leap_tool" --offline lean FirstPassAudit.lean | tee "$work/audit.log"
else
    test ! -e .lake/build
    "$stock_bin/lean" --version
    "$stock_bin/lake" --no-cache build NamedPrefix | tee "$work/build.log"
    export LEAN_PATH
    LEAN_PATH=$("$stock_bin/lake" env printenv LEAN_PATH)
    if [[ $LEAN_PATH == *'/.lake/leap/'* || -e .lake/leap ]]; then
        echo 'unexpected Leap artifacts in stock replay' >&2
        exit 1
    fi
    "$stock_bin/lean" -t0 -o .lake/build/lib/lean/FirstPassAudit.olean FirstPassAudit.lean |
        tee "$work/audit.log"
    "$stock_bin/leanchecker" --fresh -v FirstPassAudit 2>&1 | tee "$work/replay.log"
    grep -Fxq 'replaying FirstPassAudit with --fresh' "$work/replay.log"
fi
sha256sum --quiet -c "$work/model.sha256"
