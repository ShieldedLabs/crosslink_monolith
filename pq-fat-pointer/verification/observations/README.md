# Reproducing the two flat certificates

**Flat only. Recursion excluded.** The checked-in [reference digests](../../verification/fixtures/full.sha256) cover a deterministic batch, statement and proof at each height. Only the first six entries belong to this exercise. The signing keys are public test fixtures. Never use them for real votes.

## What was compared

The preserved implementation generated the same signatures, statements and proofs as the archives. A separate Rust verifier accepted each complete proof. The Lean roster comparison instead uses the caller's statement, the raw signed batch and the proof prefix. Both proofs expose the same 53,248 member bytes and reserve 81,920 bytes of hints. The vote heights differ. Requiring either height rejects a submission for the other, even if the caller accepts the submitted signer bitmap.

The Lean comparisons leave the hints and proof body unauthenticated. The agreement of these examples does not establish production verifier correspondence, completeness or soundness.

## Generate and verify the files

Use an x86-64 Linux checkout with the locked packages cached. In Bash, start in its `pq-fat-pointer` directory. Build inside the engine directory so Cargo reads its native CPU settings. The process address-space limit applies to the Rust fixtures, prover and verifier.

```bash
set -euo pipefail
files=$(mktemp -d)
echo "$files"
(cd engine && cargo build --locked --offline --release)
cargo build --locked --offline --release --manifest-path statement/Cargo.toml --example fixture
head -6 verification/fixtures/full.sha256 > "$files/flat.sha256"
(
    ulimit -v 8388608
    export RUST_MIN_STACK=8388608 RAYON_NUM_THREADS=12
    for h in 10 11; do
        statement/target/release/examples/fixture 1024 "$files/h$h.batch" "$files/h$h.public" "$h"
    done
    export RAYON_NUM_THREADS=16
    bin="$PWD/engine/target/release/crosslink-engine"
    cd "$files"
    for h in 10 11; do
        "$bin" flat prove "h$h.batch" "h$h.proof"
        "$bin" flat verify "h$h.public" "h$h.proof"
    done
    sha256sum -c flat.sha256
    cmp -n 53248 h10.proof h11.proof
    for repeat in 2 3 4 5; do
        for h in 10 11; do
            "$bin" flat verify "h$h.public" "h$h.proof"
        done
    done
)
```
