#!/usr/bin/env bash
# Run after cargo build --release --features vm-prototype. The binary accepts at most eight seats.
set -euo pipefail
cd "$(dirname "$0")"
batch=${1:?path to a small fixture}
public=${2:?path to the matching public statement}
runs=${3:-7}
bin=target/release/crosslink-engine
out=$(mktemp)
trap 'rm -f "$out"' EXIT
sha256sum "$batch" "$public"
for ((i=1;i<=runs;i++)); do
    order=(direct gkr)
    if ((i%2 == 0)); then order=(gkr direct); fi
    for method in "${order[@]}"; do
        echo "trial=$i method=$method"
        env time -f 'rss_kib=%M' "$bin" "$method" prove "$batch" "$out"
        "$bin" "$method" verify "$public" "$out"
    done
done
