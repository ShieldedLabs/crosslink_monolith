#!/usr/bin/env bash
# Run from pq-fat-pointer in the pinned checkout after engine/setup.sh.
set -euo pipefail
root=$PWD
echo "d3640aad8a67d1768b419ac9d5a5f6c175ff9b0827b066aba62fbda7190457c5  engine/examples/whir_geometry.rs" | sha256sum -c -
out=$(mktemp -d)
echo "Scratch directory $out"
mkdir -p "$out/engine/examples"
cp -a engine/{.cargo,Cargo.toml,Cargo.lock,src} "$out/engine/"
for path in engine/upstream engine/proof-hash engine/host-clmul lean statement blincs native-blake3; do
    ln -s "$root/$path" "$out/$path"
done
cp engine/examples/whir_geometry.rs "$out/engine/examples/load561.rs"
# stack_shape for 712 * 1024 calls, with the same 2^16-call blocks.
sed -e 's/mu: 27,/mu: 28,/' -e 's/n_lanes: 54,/n_lanes: 36,/' \
    -e 's/GROUPS: usize = 9;/GROUPS: usize = 12;/' \
    -e 's/ACTIVE: usize = 574_464;/ACTIVE: usize = 729_088;/' \
    engine/examples/whir_geometry.rs > "$out/engine/examples/load712.rs"
timer=$(type -P time)
cd "$out/engine"
cargo build --locked --offline --release --example load561 --example load712
ulimit -c 0
echo 0 > /proc/self/coredump_filter
export _RJEM_MALLOC_CONF=retain:false,dirty_decay_ms:0,muzzy_decay_ms:0,narenas:4
ulimit -v 8388608
export RUST_MIN_STACK=8388608 RAYON_NUM_THREADS=16
echo 'pair,calls,commit_us,open_us,total_us,verify_us,bytes,trace_us,wall_s,peak_rss_kib' > "$out/geometry.csv"
for pair in 1 2 3 4 5 6; do
    order=(561 712)
    if (( pair % 2 == 0 )); then order=(712 561); fi
    for n in "${order[@]}"; do
        base="$out/$pair-$n"
        "$timer" -f '%e,%M' -o "$base.time" "target/release/examples/load$n" \
            1 "$base.whir" "$base.trace" reuse > "$base.log"
        for ext in whir trace; do cmp "$base.$ext" "$out/1-$n.$ext"; done
        printf '%s,%s,%s,%s\n' "$pair" "$((n*1024))" \
            "$(tail -1 "$base.log" | cut -d, -f2-)" "$(cat "$base.time")" | tee -a "$out/geometry.csv"
    done
done
