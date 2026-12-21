#!/usr/bin/env bash
# Complete replay. Reuse only public, digest-checked inputs from an earlier
# M3 run when their directory is supplied. Never reuse its Lean build.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
v=$(realpath "$here/../..")
if [[ $# -lt 1 || $# -gt 2 ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY [M3_FIXTURE_DIRECTORY]" >&2
    exit 2
fi
(cd "$here" && sha256sum --quiet -c source.sha256)
if [[ $# == 2 ]]; then fixtures=$(realpath -e "$2"); fi
bash "$here/kernel.sh" "$1"
work=$(realpath "$1")
cmp "$work/audit.log" "$here/declarations.txt"
unset LEAN_PATH LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
export ELAN_TOOLCHAIN LEAN_PATH
ELAN_TOOLCHAIN=$(<"$work/formal/lean-toolchain")
bin=$(dirname "$(elan which lean)")
export PATH="$bin:$PATH" LEAN_NUM_THREADS=6 RUST_MIN_STACK=8388608
LEAN_PATH="$work/formal:$(cat "$work/formal/lean.path")"
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=6
cargo test --locked --offline --manifest-path "$v/rust/Cargo.toml"
cargo build --locked --offline --release --manifest-path "$v/rust/Cargo.toml" --example roster
if [[ $# == 2 ]]; then
    bash "$v/protocol/fixtures/build.sh" "$work/driver"
else
    fixtures="$work"
    cp "$v/protocol/ProtocolCases.lean" "$work/formal/"
    (cd "$v/../statement" && cargo build --locked --offline --release --target-dir target \
        --example fixture --example mask_fixture)
    bash "$v/protocol/fixtures/check.sh" "$work" "$bin/lean"
fi
python3 -B "$v/check_application.py" --full-fixtures "$fixtures" --formal "$work/formal" \
    --lean "$bin/lean" --evidence "$work/vote.tsv" | tee "$work/agreement.log"
stems=(s1 s2 s8 s32 s256 sparse h10 h11)
(
    cd "$fixtures"
    head -6 "$v/../engine/measurements/blake3/full.sha256" | sha256sum --quiet -c -
    sha256sum --quiet -c "$v/protocol/small.sha256"
    sha256sum --quiet -c "$v/protocol/v4.sha256"
)
rustc --edition 2021 -D warnings -O "$here/cases.rs" -o "$work/relay-cases"
for stem in "${stems[@]}"; do
    src="$fixtures/$stem"
    (
        ulimit -c 0
        ulimit -v 8388608
        export RAYON_NUM_THREADS=8
        "$work/driver/vectors" compare "$src.public" "$src.v4" "$src.proof" "$work/$stem.new-fs"
    )
    cmp "$src.fs" "$work/$stem.new-fs"
    "$v/../statement/target/release/examples/witness_check" "$src.public" "$src.batch" \
        | grep -Fxq accept
    "$work/relay-cases" "$src" "$work/$stem.slots" > "$work/$stem.rs.txt"
    echo "$stem signed batch and both proof formats verified."
done
check_fixture() {
    local stem=$1
    (cd "$work/formal" && "$bin/lean" -s 131072 --run "$here/RelayCases.lean" \
        "$fixtures/$stem" "$work/$stem.slots") > "$work/$stem.lean.txt"
    cmp "$work/$stem.rs.txt" "$work/$stem.lean.txt"
}
for stem in "${stems[@]}"; do
    check_fixture "$stem"
    printf '%s ' "$stem"
    cat "$work/$stem.lean.txt"
done | tee "$work/relay-results.txt"
cmp "$work/relay-results.txt" "$here/cases.txt"
(cd "$here" && sha256sum --quiet -c source.sha256)
