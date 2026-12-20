#!/usr/bin/env bash
# Development and independent kernel checks of the M3 design candidate.
set -euo pipefail
cd "$(dirname "$0")/.."
v=$PWD
(cd protocol && sha256sum -c source.sha256)
if [[ $# == 1 && $1 == --leap ]]; then
    cd ../formal
    exec leap --offline lean "$v/protocol/FlatProtocol.lean"
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash protocol/check.sh --leap | NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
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
cd ../engine
sha256sum -c "$v/protocol/engine.sha256"
cargo build --locked --offline --release
cargo test --locked --offline --release --lib
engine=$PWD/target/release/crosslink-engine
fixture=$PWD/../statement/target/release/examples/fixture
head -n 6 measurements/blake3/full.sha256 > "$work/full.sha256"
cd "$work"
for spec in 1:10 2:10 8:10 32:10 256:10 1024:10 1024:11; do
    n=${spec%:*}
    height=${spec#*:}
    file="s$n"
    if [[ $n == 1024 ]]; then file="h$height"; fi
    "$fixture" "$n" "$file.batch" "$file.public" "$height"
    (
        ulimit -v 8388608
        ulimit -c 0
        export RAYON_NUM_THREADS=16
        "$engine" flat prove "$file.batch" "$file.proof"
        "$engine" flat verify "$file.public" "$file.proof"
    )
    (
        cd formal
        "$bin/lean" -s 131072 --run ProtocolCases.lean "../$file.public" "../$file.proof" "../$file.batch"
    ) | tee "$file.log"
done
sha256sum -c full.sha256
sha256sum -c "$v/protocol/small.sha256"
cat s{1,2,8,32,256}.log h{10,11}.log | cmp - "$v/protocol/cases.txt"
for src in FlatProtocol ProtocolAudit ProtocolCases; do
    cmp "formal/$src.lean" "$v/protocol/$src.lean"
done
