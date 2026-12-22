# Reproducing the two flat certificates

**Flat only. Recursion excluded.** The [observations](flat-2026-12-20.txt) describe two compatibility checks. The checked-in [reference digests](../../engine/measurements/blake3/full.sha256) cover a deterministic batch, statement and proof at each height. Only the first six entries belong to this exercise. The signing keys are public test fixtures. Never use them for real votes.

## What was compared

The preserved implementation generated the same signatures, statements and proofs as the archives. A separate Rust verifier accepted each complete proof. The Lean roster comparison instead uses the caller's statement, the raw signed batch and the proof prefix. Both proofs expose the same 53,248 member bytes and reserve 81,920 bytes of hints. The vote heights differ. Requiring either height rejects a submission for the other, even if the caller accepts the submitted signer bitmap.

The Lean comparisons leave the hints and proof body unauthenticated. The agreement of these examples does not establish production verifier correspondence, completeness or soundness.

## Generate and verify the files

Use an x86-64 Linux checkout of [the preserved revision](https://github.com/ShieldedLabs/crosslink_monolith/tree/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer) with the locked packages cached and GNU time installed. In Bash, start in its `pq-fat-pointer` directory. The test used Rust 1.99.1 and the default release profile. Build inside the engine directory so Cargo reads its native CPU settings. The process address-space limit applies to the Rust fixtures, prover and verifier.

```bash
set -euo pipefail
test "$(git rev-parse HEAD)" = 7cde509bb38f1cc50071a13c9f2fc0ce81f82259
files=$(mktemp -d)
echo "$files"
./engine/setup.sh
(cd engine && cargo build --locked --offline --release)
cargo build --locked --offline --release --manifest-path statement/Cargo.toml --example fixture
head -6 engine/measurements/blake3/full.sha256 > "$files/flat.sha256"
(
    ulimit -v 8388608
    export RUST_MIN_STACK=8388608 RAYON_NUM_THREADS=12
    for h in 10 11; do
        statement/target/release/examples/fixture 1024 "$files/h$h.batch" "$files/h$h.public" "$h"
    done
    export RAYON_NUM_THREADS=16
    bin="$PWD/engine/target/release/crosslink-engine"
    timer=$(type -P time)
    cd "$files"
    for h in 10 11; do
        "$timer" -f 'wall_s=%e peak_rss_kib=%M' "$bin" flat prove "h$h.batch" "h$h.proof"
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

The original run also compared all six files byte for byte against local archives. Build paths can change executable digests. Expect timings to vary. The separate verifier ran once after each proof and four more times per height in alternating order.

## Check the two votes against the caller's expectations

In the [formal branch](../README.md), finish the full replay. From its `pq-fat-pointer/verification` directory, keep `files` from above and set `replay` to the completed work directory. For the one-command reproduction this is `$run/full/replay`. This runs only the test adapters on known local files. The Lean driver uses the pinned official interpreter.

```bash
set -euo pipefail
replay="$run/full/replay"
for h in 10 11; do
    rust/target/release/examples/roster --regions "$files/h$h.public" "$files/h$h.proof"
done
(
    cd "$replay/formal"
    unset LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
    export ELAN_TOOLCHAIN=$(cat lean-toolchain)
    export LEAN_PATH=$(cat lean.path)
    bin=$(elan which lean)
    check_blincs_roster_pair() {
        "$bin" -s 131072 --run RosterComparisonCli.lean "$1" "$files/h$2.public" \
            "$files/h$3.public" "$files/h$3.batch" "$files/h$3.proof"
    }
    check_blincs_roster_pair fixed 11 11
    for policy in fixed submitted; do
        check_blincs_roster_pair "$policy" 10 11
        check_blincs_roster_pair "$policy" 11 10
    done
)
```

The main register already includes the fixed height-10 match. The additional height-11 comparison returns `match 81920 310096`. Each crossed comparison returns `no match`. The recorded run grouped these Lean cases into a single interpreter invocation.
