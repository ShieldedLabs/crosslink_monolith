#!/usr/bin/env bash
# Generate from eight pre-signed and digest-pinned legacy batches only.
# Keep the actual v5 verifier on an entirely separate public invocation.
set -euo pipefail
here=$(realpath "$(dirname "$0")")
top=$(realpath "$here/../../../..")
if [[ $# != 2 || $1 != /* || $1 == *:* ]]; then
    echo "usage: bash native.sh NEW_ABSOLUTE_DIRECTORY OLD_FIXTURES" >&2
    exit 2
fi
old=$(realpath -e "$2")
mkdir -- "$1"
work=$(realpath "$1")
cd "$old"
grep -hE '  [[:alnum:]]+\.batch$' "$top/engine/measurements/blake3/full.sha256" \
    "$top/verification/protocol/"{small,v4}.sha256 | sha256sum -c -
mkdir -p "$work/source/pq-fat-pointer" "$work/output"
cd "$top"
git ls-files -z -- engine blincs lean native-blake3 statement formal |
    tar -cf - --null -T - | tar -xf - -C "$work/source/pq-fat-pointer"
cd "$work/source/pq-fat-pointer/engine"
if [[ -d "$top/engine/upstream/.git" ]]; then
    export LEANVM_SOURCE="file://$top/engine/upstream"
fi
bash setup.sh
(cd upstream && sha256sum --quiet -c "$top/verification/recursion/upstream-active.sha256")
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS
export CARGO_TARGET_DIR="$work/target" CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=5
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
export RAYON_NUM_THREADS=8 CROSSLINK_NO_GPU=1
rustc --version
cp "$here/decisions.rs" examples/compact_decisions.rs
cp "$here/ood.rs" examples/compact_ood.rs
cargo build --locked --release --offline --example compact_v5 --example compact_decisions --example compact_ood
"$work/target/release/examples/compact_ood" > "$work/ood.bin"
cargo test --locked --release --offline --test compact_v5 -- --test-threads=1
cargo test --locked --release --offline --lib flat::v5:: -- --include-ignored --test-threads=1 |
    tee "$work/controllers.log"
grep -Fq 'upstream_rate_one_matches_all_levels_and_signer_shapes ... ok' "$work/controllers.log"
grep -Fq 'native_prelude_every_byte ... ok' "$work/controllers.log"
# Run the original iterators against the extracted production loops on
# boundary and truncated inputs. The upstream workspace has its own lock.
(
    cd upstream
    cargo test --offline --release -p verifier --lib -- transcript:: --test-threads=1 |
        tee "$work/transcript.log"
)
grep -Fq 'transcript::bulk_tests::next_scalars_agrees_with_collect ... ok' "$work/transcript.log"
grep -Fq 'transcript::tests::samples_agree_with_collect_including_cached_challenge ... ok' "$work/transcript.log"
grep -Fq 'transcript::merkle_level_tests::indexed_level_agrees_with_peekable ... ok' "$work/transcript.log"
grep -Fq 'merkle_reads_the_opening_the_doc_gives ... ok' "$work/transcript.log"
grep -Fq 'merkle_rejects_a_leaf_with_a_nonzero_left_out_word ... ok' "$work/transcript.log"
grep -Fq 'indexed_leaves_preserve_wire_and_cursors ... ok' "$work/transcript.log"
grep -Fq 'indexed_paths_preserve_every_occurrence ... ok' "$work/transcript.log"
grep -Fq 'exact_root_decision_in_both_modes ... ok' "$work/transcript.log"
exe="$work/target/release/examples/compact_v5"
cd "$work/output"
ulimit -c 0
ulimit -v 8388608
for stem in s1 s2 s8 s32 s256 sparse h10 h11; do
    "$exe" widen-fixture "$old/$stem.batch" "$stem.witness"
    "$exe" prove "$stem.witness" "$stem.public" "$stem.v5"
    "$exe" verify "$stem.public" "$stem.v5"
done
for n in 2 8; do
    p=()
    ss=()
    for ((i=1;i<=n;i++)); do
        stem="h1$((i%2))"
        p+=("$stem.public" "$stem.v5")
        ss+=("$stem.public")
    done
    "$exe" merge "full$n.rec5" "${p[@]}"
    "$exe" verify-merge "full$n.rec5" "${ss[@]}"
done
sha256sum -c "$here/certificates.sha256"
python3 -B "$here/envelope.py"
