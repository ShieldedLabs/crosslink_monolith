#!/usr/bin/env bash
# Exercise the two routing tests with only the public files. The native
# verifier checked each unmodified pair. Other histories are test inputs.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
work=$(realpath -e "${1:?expected official replay workspace}")
fixtures=$(realpath -e "${2:?expected M3 fixtures}")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$work/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=1 RUST_MIN_STACK=8388608
LEAN_PATH="$work/formal:$(cat "$work/formal/lean.path")"
(cd "$fixtures"
 head -6 "$v/../engine/measurements/blake3/full.sha256" | sha256sum --quiet -c -
 sha256sum --quiet -c "$v/protocol/small.sha256" "$v/protocol/v4.sha256")
rustc --edition=2024 -D warnings -O "$here/cases.rs" -o "$work/compare"
mkdir "$work/public"
cd "$work/public"
ulimit -c 0
ulimit -v 8388608
printf 'fixture\tcase\tduty\n' > "$work/cases.tsv"
for f in s1 s2 s8 s32 s256 sparse h10 h11; do
    cp "$fixtures/$f.public" "$fixtures/$f.v4" .
    "$work/compare" "$f" > "$f.rust"
    "$bin/lean" -j1 -s 32768 --run "$here/IssuedCases.lean" "$f" > "$f.lean"
    cmp "$f.rust" "$f.lean"
    awk -F '\t' -v stem="$f" '
        NF != 3 || $1 != stem || seen[$2]++ {exit 1}
        $2 ~ /^(exact|duplicate|earlier|miss-then-hit)$/ {if ($3!="prior") exit 1; yes++; next}
        $2 ~ /^rejected-(exact|absent)$/ {if ($3!="reject") exit 1; no++; next}
        $3 != "extract" {exit 1}
        END {if (NR!=28 || yes!=4 || no!=2) exit 1}
    ' "$f.lean"
    cat "$f.lean" >> "$work/cases.tsv"
    echo "$f public-only decisions agree"
done
