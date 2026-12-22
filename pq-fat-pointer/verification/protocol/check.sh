#!/usr/bin/env bash
# Development and independent kernel checks of the M3 design candidate.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$PWD
if [[ $# == 1 && $1 == --leap ]]; then
    cd ../formal
    exec leap --offline lean "$v/protocol/FlatProtocol.lean"
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash protocol/check.sh --leap | NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
(cd protocol && sha256sum -c source.sha256)
mkdir -- "$1"
work=$(realpath -- "$1")
mkdir -p "$work/formal/.lake"
cp -L ../formal/{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} "$work/formal/"
ln -s "$v/../formal/.lake/packages" "$work/formal/.lake/packages"
cp protocol/{FlatProtocol,ProtocolAudit,ProtocolCases}.lean "$work/formal/"
cd "$work/formal"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
export CARGO_NET_OFFLINE=true
"$bin/lean" --version
"$bin/lake" --no-cache build FlatRosterComparison FlatGoals DisclosedVote FlatPublic Blake3Chunk \
    | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
LEAN_PATH="$PWD:$(cat lean.path)"
"$bin/lean" -t0 -DautoImplicit=false -DrelaxedAutoImplicit=false -o FlatProtocol.olean FlatProtocol.lean
"$bin/lean" -t0 -o ProtocolAudit.olean ProtocolAudit.lean | tee "$work/audit.log"
cmp "$work/audit.log" "$v/protocol/declarations.txt"
"$bin/leanchecker" --fresh -v ProtocolAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying ProtocolAudit with --fresh' "$work/replay.log"

cd "$v"
cargo test --locked --offline --manifest-path rust/Cargo.toml
cargo build --locked --offline --release --manifest-path rust/Cargo.toml --example roster
python3 -B check_application.py --formal "$work/formal" --lean "$bin/lean" \
    --evidence "$work/vote.tsv" | tee "$work/agreement.log"
bash protocol/fixtures/check.sh "$work" "$bin/lean"
cd "$work"
for src in FlatProtocol ProtocolAudit ProtocolCases; do
    cmp "formal/$src.lean" "$v/protocol/$src.lean"
done
