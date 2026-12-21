#!/usr/bin/env bash
# Isolated project for either a Leap iteration or a fresh official replay.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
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
cp "$here/../FlatProtocol.lean" "$here"/Flat*.lean "$here/RelayAudit.lean" "$work/formal/"
cd "$work/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
for mod in FlatProtocol FlatRelay FlatAdvice FlatComposition FlatIssuance FlatObservation FlatPayload; do
    printf '\n[[lean_lib]]\nname = "%s"\n' "$mod" >> lakefile.toml
done
targets=(FlatComposition FlatObservation FlatPayload)
if [[ $mode == leap ]]; then
    leap build --offline "${targets[@]}"
    cp "$here/RelayCases.lean" .
    exec leap --offline lean RelayCases.lean
fi
(cd "$here/.." && sha256sum --quiet -c source.sha256)
(cd "$v/.." && sha256sum --quiet -c "$here/inputs.sha256")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
"$bin/lean" --version
"$bin/lake" --no-cache build "${targets[@]}" FlatRosterComparison | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
LEAN_PATH="$PWD:$(cat lean.path)"
if [[ $LEAN_PATH == *"/.lake/leap/"* || -e .lake/leap ]]; then
    echo "unexpected Leap build path" >&2
    exit 1
fi
for src in FlatProtocol.lean "$here"/Flat*.lean; do
    mod=$(basename "$src" .lean)
    test -s ".lake/build/lib/lean/$mod.olean"
done
"$bin/lean" -t0 -o RelayAudit.olean RelayAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v RelayAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying RelayAudit with --fresh' "$work/replay.log"
for src in "$here"/Flat*.lean "$here/RelayAudit.lean" "$here/../FlatProtocol.lean"; do
    cmp "$src" "$(basename "$src")"
done
(cd "$v/.." && sha256sum --quiet -c "$here/inputs.sha256")
