#!/usr/bin/env bash
# Separate application checks. Only this regression receives signed fixtures.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
work=$(realpath -e "${1:?expected replay workspace}")
fixtures=$(realpath -e "${2:?expected M3 fixtures}")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$work/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
LEAN_PATH="$work/formal:$(cat "$work/formal/lean.path")"
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=6
(cd "$fixtures" && head -6 "$v/../engine/measurements/blake3/full.sha256" | sha256sum --quiet -c -)
cargo test --locked --offline --manifest-path "$v/rust/Cargo.toml"
cargo build --locked --offline --release --manifest-path "$v/rust/Cargo.toml" --example roster
python3 -B "$v/check_application.py" --full-fixtures "$fixtures" --formal "$work/formal" \
    --lean "$bin/lean" --evidence "$work/vote.tsv" | tee "$work/agreement.log"
(cd "$work" && awk '$2 == "vote.tsv" || $2 == "rosters.json"' "$here/../relay/replay.txt" \
   | sha256sum --quiet -c -)
