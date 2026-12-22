#!/usr/bin/env bash
# Measure a merge of two already proved fat pointers. The verifier runs in
# a separate process and has only the two public statements and the parent.
set -euo pipefail
if (( $# != 4 && $# != 5 )); then
    echo "usage: $0 A.public A.proof B.public B.proof [PASSES]" >&2
    exit 1
fi
prover="$(dirname "$0")/target/release/crosslink-engine"
timer=$(type -P time)
dir=$(mktemp -d)
passes=${5:-5}
sha256sum "$1" "$2" "$3" "$4"
ulimit -v 8388608
echo "address_limit_kib=$(ulimit -v)"
for ((i=1;i<=passes;i++)); do
    echo "pass=$i"
    "$timer" -f 'wall_s=%e peak_rss_kib=%M' "$prover" merge prove "$dir/root" "$1" "$2" "$3" "$4"
    echo "independent"
    "$prover" merge verify "$dir/root" "$1" "$3"
    if ((i==1)); then
        cp "$dir/root" "$dir/reference"
    else
        cmp "$dir/root" "$dir/reference"
    fi
done
sha256sum "$dir/root"
