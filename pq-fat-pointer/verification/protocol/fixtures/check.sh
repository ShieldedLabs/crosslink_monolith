#!/usr/bin/env bash
# Run after building the formal project and statement examples.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
work=${1:?expected replay workspace}
lean=${2:?expected pinned Lean executable}
cd "$v/../engine"
bash "$here/build.sh" "$work/driver"
cargo build --locked --offline --release
cargo test --locked --offline --release --lib
engine=$PWD/target/release/crosslink-engine
examples=$PWD/../statement/target/release/examples
head -n 6 measurements/blake3/full.sha256 > "$work/full.sha256"
cd "$work"
files=(s1 s2 s8 s32 s256 h10 h11 sparse)
for file in "${files[@]}"; do
    case $file in
        sparse)
            # Position order, a partial final group and a strict quorum by one.
            "$examples/mask_fixture" 1024 681 3 17 900 < h10.batch > sparse.input
            head -c 238 sparse.input > sparse.public
            tail -c +239 sparse.input > sparse.batch ;;
        h*) "$examples/fixture" 1024 "$file.batch" "$file.public" "${file#h}" ;;
        s*) "$examples/fixture" "${file#s}" "$file.batch" "$file.public" 10 ;;
    esac
    (
        ulimit -v 8388608
        ulimit -c 0
        export RAYON_NUM_THREADS=16 RUST_MIN_STACK=8388608
        "$engine" flat prove "$file.batch" "$file.proof"
        "$engine" flat verify "$file.public" "$file.proof"
        driver/vectors prove "$file.batch" "$file.v4"
        driver/vectors compare "$file.public" "$file.v4" "$file.proof" "$file.fs"
    )
done
sha256sum -c full.sha256
sha256sum -c "$v/protocol/small.sha256"
sha256sum -c "$v/protocol/v4.sha256"

# Run the three arithmetic checks in parallel, independent of the Rust processes.
run_case() {
    (cd formal && "$lean" -s 131072 --run ProtocolCases.lean "../$1") > "$1.log"
}
pids=()
for file in s1 s2 sparse; do
    run_case "$file" &
    pids+=($!)
done
result=0
for file in s8 s32 s256 h10 h11; do
    run_case "$file" || result=1
done
for pid in "${pids[@]}"; do
    wait "$pid" || result=1
done
if (( result )); then exit 1; fi
cat "${files[@]/%/.log}" | tee cases.txt
cmp cases.txt "$v/protocol/cases.txt"
