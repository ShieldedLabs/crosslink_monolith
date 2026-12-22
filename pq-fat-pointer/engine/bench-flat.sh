#!/usr/bin/env bash
# Benchmark a single non-recursive certificate in fresh Linux processes.
set -euo pipefail
if [[ $# -lt 2 || $# -gt 3 ]]; then
    echo "usage: $0 BATCH PUBLIC [PASSES]" >&2
    exit 1
fi
dir=$(mktemp -d)
prover="$(dirname "$0")/target/release/crosslink-engine"
timer=$(type -P time)
passes=${3:-5}
sha256sum "$1" "$2"
ulimit -v 8388608
echo "address_limit_kib=$(ulimit -v)"
for ((i=1;i<=passes;i++)); do
    echo "pass=$i"
    "$timer" -f 'wall_s=%e peak_rss_kib=%M' "$prover" flat prove "$1" "$dir/run.proof"
    "$prover" flat verify "$2" "$dir/run.proof"
    if ((i==1)); then
        cp "$dir/run.proof" "$dir/flat.proof"
    else
        cmp "$dir/flat.proof" "$dir/run.proof"
    fi
done
sha256sum "$dir/flat.proof"
