#!/usr/bin/env bash
# Start in an empty project. Only the pinned external packages are shared.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
base=$v/protocol/relay
access=$v/protocol/public-access
origin=$v/protocol/issuance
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
    "$access/FlatPublicView.lean" "$origin"/Flat{Service,Schedule}.lean "$here"/Flat*.lean)
cp "${src[@]}" "$here/IssuedAudit.lean" "$work/formal/"
cd "$work/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
ulimit -c 0
for file in "${src[@]}"; do
    mod=$(basename "$file" .lean)
    printf '\n[[lean_lib]]\nname = "%s"\n' "$mod" >> lakefile.toml
done
if [[ $mode == leap ]]; then
    leap build --offline -j6 FlatIssuedInbox FlatRosterComparison
    cp "$here/IssuedCases.lean" "$here/InboxCases.lean" .
    leap --offline lean IssuedCases.lean
    leap --offline lean InboxCases.lean
    exec leap --offline lean IssuedAudit.lean
fi
check_inputs() {
    for path in "$v/protocol" "$base" "$access" "$origin"; do
        (cd "$path" && sha256sum --quiet -c source.sha256)
    done
    (cd "$v/.." && sha256sum --quiet -c "$base/inputs.sha256" "$origin/inputs.sha256" \
        "$here/inputs.sha256")
}
check_inputs
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
"$bin/lean" --version
test ! -e .lake/build
"$bin/lake" --no-cache build FlatIssuedInbox FlatRosterComparison | tee "$work/build.log"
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
"$bin/lean" -t0 -o IssuedAudit.olean IssuedAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v IssuedAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying IssuedAudit with --fresh' "$work/replay.log"
for file in "${src[@]}" "$here/IssuedAudit.lean"; do
    cmp "$file" "$(basename "$file")"
done
check_inputs
