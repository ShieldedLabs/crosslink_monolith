#!/usr/bin/env bash
# Run only in fresh output after kernel.sh and driver.sh. Each invocation
# of the proof generator and each test process has an 8 GiB address limit.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
work=$(realpath -e "${1:?expected official replay workspace}")
fixtures=$(realpath -e "${2:?expected M3 fixtures}")
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$work/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=1 RUST_MIN_STACK=8388608 RAYON_NUM_THREADS=16
LEAN_PATH="$work/formal:$(cat "$work/formal/lean.path")"
ulimit -c 0
ulimit -v 8388608
pinned() {
    (cd "$fixtures"
     head -6 "$v/../engine/measurements/blake3/full.sha256" | sha256sum --quiet -c -
     sha256sum --quiet -c "$v/protocol/small.sha256" "$v/protocol/v4.sha256")
}
pinned
mkdir "$work/requests"
cd "$work/requests"
driver="$work/driver/origins"
# The list-based fixture interpreter needs only one worker. Reserve
# 32 MiB per thread for these checks alongside the mapped proof libraries.
lean_case=("$bin/lean" -j1 -s 32768 --run "$here/OriginCases.lean")
pairs=(s1 s2 s8 s32 s256 sparse h10 h11)
joins=(s8 h10)
for f in "${pairs[@]}"; do
    "$driver" pair "$fixtures/$f" > "$f.pair.rust"
    echo "$f paired Rust requests checked"
done
for f in "${joins[@]}"; do
    "$driver" split "$fixtures/$f" "$fixtures/h11" "$f"
    "$driver" combine "$f" "$f.combined.rust" > "$f.join.rust"
    cmp "$fixtures/$f.batch" "$f.combined.rust"
    echo "$f Rust coverage checked"
done
# Logic for a pair and for a join runs in separate processes. In the
# second case no path to the target signed input is passed to either reader.
check_pairs() {
    for f in "${pairs[@]}"; do
        "${lean_case[@]}" pair "$fixtures/$f" > "$f.pair.lean"
        cmp "$f.pair.rust" "$f.pair.lean"
        echo "$f Lean request checked"
    done
}
check_joins() {
    for f in "${joins[@]}"; do
        "${lean_case[@]}" combine "$f" "$f.combined.lean" > "$f.join.lean"
        cmp "$f.join.rust" "$f.join.lean"
        cmp "$f.combined.lean" "$f.combined.rust"
        cmp "$f.combined.lean" "$fixtures/$f.batch"
        echo "$f Lean coverage checked"
    done
}
check_pairs &
pairs_pid=$!
check_joins &
joins_pid=$!
failed=0
wait "$pairs_pid" || failed=1
wait "$joins_pid" || failed=1
test "$failed" = 0
{
    printf 'fixture\tseats\tsigners\tv4_bytes\tmanaged_input_bytes\toutside_input_bytes\n'
    for f in "${pairs[@]}"; do
        printf '%s\t' "$f"
        cat "$f.pair.lean"
    done
} > "$work/pairs.tsv"
{
    printf 'fixture\tseats\ta\tb\toverlap\tunion\tcombined_batch_bytes\n'
    for f in "${joins[@]}"; do
        printf '%s\t' "$f"
        cat "$f.join.lean"
    done
} > "$work/joins.tsv"
sha256sum {s8,h10}/{a,b,c,d}.{public,batch,v4} {s8,h10}.combined.{lean,rust} > "$work/splits.sha256"
pinned
cat "$work"/{pairs,joins}.tsv
