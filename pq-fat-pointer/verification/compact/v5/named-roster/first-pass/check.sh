#!/usr/bin/env bash
# Replay both generations of the flat verifier at the first-pass boundary.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
mode=stock
assembly=workspace
target=NamedPrefix
audit=FirstPassAudit
reduction=0
while [[ ${1:-} == --* ]]; do
    case "$1" in
        --leap) mode=leap ;;
        --signer) assembly=full_workspace; target=NamedWorkerCoverage; audit=NamedWorkerFinalAudit ;;
        --reduction) assembly=full_workspace; reduction=1 ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift
done
if [[ $# != 2 || $2 != /* || $2 == *:* ]]; then
    echo 'usage: bash check.sh [--leap] [--signer|--reduction] HISTORICAL_CHECKOUT NEW_ABSOLUTE_DIRECTORY' >&2
    exit 2
fi
if (( reduction )); then
    target=NamedReductionAudit
    audit=NamedReductionAudit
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
python3 "$old/pq-fat-pointer/verification/compact/v5/$assembly.py" "$work/historical"
python3 "$here/../assemble.py" "$work/formal"
extra=()
if [[ $assembly == full_workspace ]]; then
    signer=$(realpath "$here/../signer")
    mkdir "$work/signer-extraction"
    python3 "$signer/extract.py" "$old/pq-fat-pointer" "$work/signer-extraction" |
        tee "$work/signer-extraction.log"
    cp "$work/signer-extraction/NamedWorker.lean" "$work/historical/"
    cp "$signer"/{NamedWorkerFlow,NamedWorkerPlan,NamedWorkerName,NamedWorkerRel,NamedWorkerReference}.lean         "$work/historical/"
    extra+=(NamedWorkerReference Lookup.Batch LinksProof.Run LinksOuter.Handoff LinkParallel.Join)
    cp "$here"/{NamedWorkerBridge,NamedWorkerBatch,NamedWorkerEvaluate,NamedWorkerLink,NamedWorkerHandoff,SignerDispatch,NamedWorkerDispatch,NamedWorkerCoverage,NamedWorkerFinalAudit}.lean "$work/formal/"
    cat >>"$work/formal/lakefile.toml" <<'CONFIG'

[[lean_lib]]
name = "NamedWorkerBridge"

[[lean_lib]]
name = "NamedWorkerBatch"

[[lean_lib]]
name = "NamedWorkerEvaluate"

[[lean_lib]]
name = "NamedWorkerLink"

[[lean_lib]]
name = "NamedWorkerHandoff"

[[lean_lib]]
name = "SignerDispatch"

[[lean_lib]]
name = "NamedWorkerDispatch"

[[lean_lib]]
name = "NamedWorkerCoverage"

[[lean_lib]]
name = "FirstPassAudit"
CONFIG
fi
if (( reduction )); then
    python3 "$here/check_reduction_sources.py" "$work/reduction-source" "$old/pq-fat-pointer" "$work/formal" |
        tee "$work/reduction-source.log"
    extra+=(Reduce.Agreement)
    modules=(NamedReduceLayout NamedReduceContext NamedLinksEntry NamedReduceControl NamedReduceGkr
        NamedReducePack NamedReduceFinish NamedReduceLink NamedReduceVerifier NamedWorkerFinalAudit NamedReductionAudit)
    for mod in "${modules[@]}"; do
        cp "$here/$mod.lean" "$work/formal/"
        printf '\n[[lean_lib]]\nname = "%s"\n' "$mod" >>"$work/formal/lakefile.toml"
    done
    cat >>"$work/formal/lakefile.toml" <<'CONFIG'

[[lean_lib]]
name = "NamedRustLinks"
globs = ["NamedRustLinks.+"]
CONFIG
fi
python3 "$here/relocate.py" "$work/formal" "$work/historical" "${extra[@]}"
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
    "$leap_tool" build --offline -j4 "$target" | tee "$work/build.log"
    if [[ $audit == NamedWorkerFinalAudit ]]; then
        "$leap_tool" --offline lean FirstPassAudit.lean | tee "$work/base-audit.log"
    fi
    if (( reduction )); then
        printf '%s\n' "Audit declarations compiled with the development runner." | tee "$work/audit.log"
    else
        "$leap_tool" --offline lean "$audit.lean" | tee "$work/audit.log"
    fi
else
    test ! -e .lake/build
    "$stock_bin/lean" --version
    "$stock_bin/lake" --no-cache build "$target" | tee "$work/build.log"
    export LEAN_PATH
    LEAN_PATH=$("$stock_bin/lake" env printenv LEAN_PATH)
    if [[ $LEAN_PATH == *'/.lake/leap/'* || -e .lake/leap ]]; then
        echo 'unexpected Leap artifacts in stock replay' >&2
        exit 1
    fi
    if [[ $audit == NamedWorkerFinalAudit ]]; then
        "$stock_bin/lean" -t0 -o .lake/build/lib/lean/FirstPassAudit.olean FirstPassAudit.lean |
            tee "$work/base-audit.log"
    fi
    "$stock_bin/lean" -t0 -o ".lake/build/lib/lean/$audit.olean" "$audit.lean" |
        tee "$work/audit.log"
    "$stock_bin/leanchecker" --fresh -v "$audit" 2>&1 | tee "$work/replay.log"
    grep -Fxq "replaying $audit with --fresh" "$work/replay.log"
fi
sha256sum --quiet -c "$work/model.sha256"
