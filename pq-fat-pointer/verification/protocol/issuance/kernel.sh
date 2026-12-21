#!/usr/bin/env bash
# A new build tree for each invocation. The official run never calls Leap.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
base=$v/protocol/relay
access=$v/protocol/public-access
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
mkdir -p "$work/formal/.lake"
cp -L "$v"/../formal/{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} "$work/formal/"
ln -s "$v/../formal/.lake/packages" "$work/formal/.lake/packages"
src=("$v/protocol/FlatProtocol.lean" "$base"/Flat{Relay,Advice,Issuance,Observation,Payload}.lean
    "$access/FlatPublicView.lean" "$here"/Flat*.lean)
cp "${src[@]}" "$here/OriginAudit.lean" "$work/formal/"
cd "$work/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
for file in "${src[@]}"; do
    mod=$(basename "$file" .lean)
    printf '\n[[lean_lib]]\nname = "%s"\n' "$mod" >> lakefile.toml
done
if [[ $mode == leap ]]; then
    leap build --offline FlatSelectedGame
    cp "$here/OriginCases.lean" .
    leap --offline lean OriginCases.lean
    exec leap --offline lean OriginAudit.lean
fi
(cd "$v/protocol" && sha256sum --quiet -c source.sha256)
(cd "$base" && sha256sum --quiet -c source.sha256)
(cd "$access" && sha256sum --quiet -c source.sha256)
(cd "$v/.." && sha256sum --quiet -c "$base/inputs.sha256" "$here/inputs.sha256")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
"$bin/lean" --version
"$bin/lake" --no-cache build FlatSelectedGame FlatRosterComparison | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
LEAN_PATH="$PWD:$(cat lean.path)"
if [[ $LEAN_PATH == *"/.lake/leap/"* || -e .lake/leap ]]; then
    echo "unexpected Leap build path" >&2
    exit 1
fi
for file in "${src[@]}"; do
    mod=$(basename "$file" .lean)
    test -s ".lake/build/lib/lean/$mod.olean"
done
"$bin/lean" -t0 -o OriginAudit.olean OriginAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v OriginAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying OriginAudit with --fresh' "$work/replay.log"
for file in "${src[@]}" "$here/OriginAudit.lean"; do
    cmp "$file" "$(basename "$file")"
done
(cd "$v/.." && sha256sum --quiet -c "$base/inputs.sha256" "$here/inputs.sha256")
