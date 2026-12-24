#!/usr/bin/env bash
# Rebuild the local child constraints and replay their complete stock Lean closure.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
root=$(realpath "$here/../../../..")
if [[ $# != 2 || $2 != /* || $2 == *:* ]]; then
    echo 'usage: bash check.sh STOCK_FLAT_REDUCTION_OUTPUT NEW_ABSOLUTE_DIRECTORY' >&2
    exit 2
fi
flat=$(realpath -e "$1")
mkdir -- "$2"
work=$(realpath "$2")
grep -Fxq 'replaying NamedReductionAudit with --fresh' "$flat/replay.log"
test ! -e "$flat/formal/.lake/leap"
(cd "$flat/formal" && sha256sum --quiet -c "$flat/model.sha256")
(cd "$root" && sha256sum --quiet -c "$here/inputs.sha256")
python3 -B "$here/project_quorum.py" "$root" "$work/quorum-projection" | tee "$work/quorum-projection.log"
python3 -B "$here/project_reader.py" "$root" "$work/reader-projection" | tee "$work/reader-projection.log"
python3 -B "$here/project_keyed.py" "$root" "$work/keyed-projection" | tee "$work/keyed-projection.log"
python3 -B "$here/project_observe.py" "$root" "$work/observe-projection" | tee "$work/observe-projection.log"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_NUM_THREADS=4 LAKE_ARTIFACT_CACHE=false
ELAN_TOOLCHAIN=$(<"$flat/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH"
export LEAN_PATH
LEAN_PATH="$work/formal:$(cd "$flat/formal" && "$bin/lake" env printenv LEAN_PATH)"
[[ $LEAN_PATH != *'/.lake/leap/'* ]]
ulimit -c 0
mkdir "$work/formal"
cp -r "$here/Quorum" "$here/Reader" "$here/Keyed" "$here/Observe" "$work/formal/"
cp "$here"/{FullBound,FullQuorum,FullSwitch,FullNeighbours,QuorumBorrow,QuorumAdd,QuorumRows,QuorumEntry,FullTranscript,FullUpperBinding,ReaderSlots,ReaderFrame,ReaderSqueeze,ReaderBytes,KeyedIo,KeyedLoop,KeyedSchedule,KeyedEncoding,KeyedCorrespondence,ObserveCore,ObserveChallenge,FullChildAudit}.lean \
    "$work/formal/"
cd "$work/formal"
find . -name '*.lean' -type f -print0 | sort -z | xargs -0 sha256sum > "$work/model.sha256"
modules=(Quorum/TypesExternal Quorum/Types Quorum/FunsExternal Quorum/Funs
    FullQuorum QuorumBorrow QuorumAdd QuorumRows QuorumEntry FullBound FullSwitch FullNeighbours
    FullTranscript FullUpperBinding Reader/TypesExternal Reader/Types Reader/FunsExternal
    Reader/Funs ReaderSlots ReaderFrame ReaderSqueeze ReaderBytes
    Keyed/TypesExternal Keyed/Types Keyed/FunsExternal Keyed/Funs KeyedIo KeyedLoop
    KeyedSchedule KeyedEncoding KeyedCorrespondence
    Observe/TypesExternal Observe/Types Observe/FunsExternal Observe/Funs ObserveCore ObserveChallenge)
"$bin/lean" --version
for m in "${modules[@]}"; do
    echo "Building $m"
    "$bin/lean" -o "$m.olean" "$m.lean"
done
"$bin/lean" -t0 -o FullChildAudit.olean FullChildAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v FullChildAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying FullChildAudit with --fresh' "$work/replay.log"
sha256sum --quiet -c "$work/model.sha256"
