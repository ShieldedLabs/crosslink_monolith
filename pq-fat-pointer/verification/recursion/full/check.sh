#!/usr/bin/env bash
# Isolate the patched engine, test both proving directions, and keep proof
# generation and verification in different processes. Only the prover is
# given paths to child packets. Requires pinned v5 fixture outputs.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
top=$(realpath "$here/../../..")
if [[ $# != 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash check.sh NEW_ABSOLUTE_DIRECTORY V5_FIXTURES" >&2
    exit 2
fi
cases=$(realpath -e "$2")
(cd "$cases" && sha256sum --quiet -c "$top/verification/compact/v5/cases/certificates.sha256")
mkdir -- "$1"
work=$(realpath "$1")
mkdir -p "$work/source/pq-fat-pointer" "$work/recipient"
cd "$top"
git ls-files -z -- engine blincs lean native-blake3 statement formal |
    tar -cf - --null -T - | tar -xf - -C "$work/source/pq-fat-pointer"
cd "$work/source/pq-fat-pointer/engine"
if [[ -d "$top/engine/upstream/.git" ]]; then
    export LEANVM_SOURCE="file://$top/engine/upstream"
fi
bash setup.sh
(cd upstream && sha256sum --quiet -c "$here/../upstream-active.sha256")
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
export CARGO_TARGET_DIR="$work/target" CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=5
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
export RAYON_NUM_THREADS=8 CROSSLINK_POOL_THREADS=8 CROSSLINK_NO_GPU=1
ulimit -c 0
rustc --version
cargo --version
cargo build --locked --release --offline --example full_pair
cargo test --locked --release --offline -p native-blake3 --lib -- \
    upper_half low_memory_tiers_match_the_stored_reduction \
    reused_planes_overwrite_stale_bits_and_partial_rows \
    reject_unavailable_row_boundaries_before_sampling \
    transposed_storage_requires_a_full_tier_zero_batch sumcheck::projected::tests --test-threads=1
cargo test --locked --release --offline --test parent_frame
cargo test --locked --release --offline --lib gkr::tests -- --test-threads=1
CROSSLINK_FULL_FIXTURES="$cases" cargo test --locked --release --offline --lib flat::full:: \
    -- --include-ignored --test-threads=1 --nocapture
# The parent patch also has an independent scalar transform oracle.
# This checkout is disposable. Cargo may update the upstream workspace
# lockfile to include local path dependencies applied by setup.sh.
(
    cd upstream
    cargo test --release --offline -p pcs --lib -- ntt::tests:: --test-threads=1 | tee "$work/ntt.log"
    grep -q 'split_lead_matches_scalar_including_the_full_parent_domain ... ok' "$work/ntt.log"
    grep -q 'split49_delivers_padded_rows_and_reopens_the_same_words ... ok' "$work/ntt.log"
)
cd "$work/recipient"
exe="$CARGO_TARGET_DIR/release/examples/full_pair"
export _RJEM_MALLOC_CONF=retain:false,narenas:4 CROSSLINK_LOW_MEMORY=2
ulimit -v 8388608
for pair in 's1 s2' 's8 sparse' 'h10 h11'; do
    read -r a b <<< "$pair"
    cp "$cases/$a.public" "$cases/$b.public" .
    "$exe" prove "$a.public" "$b.public" "$cases/$a.v5" "$cases/$b.v5" "$a-$b.full"
    if [[ "$a-$b" == h10-h11 ]]; then
        # Tier zero stages both full signer groups in the committed buffer.
        # Tier two above uses the ordinary witness packer.
        CROSSLINK_LOW_MEMORY=0 "$exe" prove "$a.public" "$b.public" \
            "$cases/$a.v5" "$cases/$b.v5" "$a-$b.tier0"
        cmp "$a-$b.full" "$a-$b.tier0"
    fi
    "$exe" verify "$a.public" "$b.public" "$a-$b.full"
    if "$exe" verify "$b.public" "$a.public" "$a-$b.full" 2>err.log; then
        echo "accepted reversed public statements" >&2
        exit 1
    fi
    grep -q 'rejected full parent' err.log
    sha256sum "$a-$b.full"
done
sha256sum -c "$here/parents.sha256"
echo "Independent full parent verification and negative controls passed."
