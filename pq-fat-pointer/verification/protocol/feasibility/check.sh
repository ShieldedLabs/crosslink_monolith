#!/usr/bin/env bash
# Audit the M3 feasibility analysis in its own project. No engine changes.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
mode=official
if [[ ${1:-} == --leap ]]; then
    mode=leap
    shift
fi
if [[ $# != 1 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh [--leap] NEW_ABSOLUTE_DIRECTORY" >&2
    exit 2
fi
mkdir -- "$1"
work=$(realpath "$1")
mkdir -p "$work/formal/.lake"
cp -L "$v"/../formal/{*.lean,lean-toolchain,lakefile.toml,lake-manifest.json} "$work/formal/"
ln -s "$v/../formal/.lake/packages" "$work/formal/.lake/packages"
cp "$here/../FlatProtocol.lean" "$here"/*.lean "$work/formal/"
cd "$work/formal"
printf '\n[[lean_lib]]\nname = "FlatProtocol"\n\n[[lean_lib]]\nname = "FlatFeasibility"\n' >> lakefile.toml
if [[ $mode == leap ]]; then
    exec leap build --offline FlatFeasibility
fi
(cd "$here/.." && sha256sum --quiet -c source.sha256)
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN
ELAN_TOOLCHAIN=$(<lean-toolchain)
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LAKE_ARTIFACT_CACHE=false LAKE_CACHE_DIR="$PWD/.lake/cache"
export LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608 CARGO_NET_OFFLINE=true
"$bin/lean" --version
"$bin/lake" --no-cache build FlatFeasibility FlatRosterComparison | tee "$work/build.log"
"$bin/lake" env printenv LEAN_PATH > lean.path
export LEAN_PATH
LEAN_PATH="$PWD:$(cat lean.path)"
"$bin/lean" -t0 -o FeasibilityAudit.olean FeasibilityAudit.lean | tee "$work/audit.log"
"$bin/leanchecker" --fresh -v FeasibilityAudit 2>&1 | tee "$work/replay.log"
grep -Fxq 'replaying FeasibilityAudit with --fresh' "$work/replay.log"
"$bin/lean" --run Counts.lean > "$work/counts.txt"
bash "$here/counts.sh" "$work/sizing" > "$work/driver.txt"
cmp "$work/counts.txt" "$work/driver.txt"
cmp "$work/counts.txt" "$here/counts.txt"
cmp "$work/audit.log" "$here/declarations.txt"
cmp "$here/../FlatProtocol.lean" FlatProtocol.lean
for file in "$here"/*.lean; do cmp "$file" "$(basename "$file")"; done
cd "$v"
cargo test --locked --offline --manifest-path rust/Cargo.toml
cargo build --locked --offline --release --manifest-path rust/Cargo.toml --example roster
python3 -B check_application.py --formal "$work/formal" --lean "$bin/lean" \
    --evidence "$work/vote.tsv" | tee "$work/agreement.log"
