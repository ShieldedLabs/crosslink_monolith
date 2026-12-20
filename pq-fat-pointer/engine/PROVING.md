# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Borrowed BLAKE3 words and parallel block copies

The reference is `d4fa0fce`. The measured build is `974ad96b`.
Each workload used 24 fresh processes per build on Intel and 12 on Apple. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/borrowed-words/x64-flat.csv) | 1.49615 s | **1.49450 s** | 0.11% | 13/24 | 1.5314 s | 9.059 ms | 4.356 GiB |
| [Intel merge](measurements/borrowed-words/x64-merge.csv) | 74.9580 ms | **71.7900 ms** | 4.23% | 16/24 | 89.383 ms | 14.459 ms | 215.8 MiB |
| [Apple flat](measurements/borrowed-words/m4-flat.csv) | 1.49510 s | **1.46395 s** | 2.08% | 9/12 | 1.5029 s | 4.694 ms | 4.225 GiB |
| [Apple merge](measurements/borrowed-words/m4-merge.csv) | 55.3915 ms | **54.6665 ms** | 1.31% | 12/12 | 67.627 ms | 8.505 ms | 153.3 MiB |

### What changed

A word in the dense [BLAKE3 circuit](../native-blake3/src/circuit.rs)
contains 32 extension-field elements and occupies 768 bytes. Each of
the seven rounds now borrows its inputs and permutes references to the
message words. The [sumcheck](../native-blake3/src/sumcheck.rs) copies
the active rows in parallel at the block boundary, preserving the order
required for the opening. The round schedule, proof format and verifier
equations stay the same.

CircleCI compared `fb246d20` and `d1fcffe7` on one virtual M4 Pro.
Apple flat proving improved by 2.08% using the two medians and 1.36%
using the median of pairwise changes. The candidate won 9 of 12 pairs.
The median BLAKE3 stage fell from 721.0 to 692.9 ms. The sample
coefficients of variation were 1.45% for candidate flat times and
0.53% for merges. All 12 merges were faster. The Intel flat median
changed by 0.11%, too little to distinguish from normal timing variation.

### Order control and independent confirmation

The first 12 Intel pairs gave 1.48460 and 1.47830 s for flat proofs
and 73.2560 and 70.9215 ms for merges. Swapping the executable names
gave 1.50420 and 1.51415 s for [flat proofs](measurements/borrowed-words/x64-swapped-flat.csv)
and 75.2640 and 73.9710 ms for [merges](measurements/borrowed-words/x64-swapped-merge.csv)
in the same build order. The checker matches the
[executable digests](measurements/borrowed-words/x64-swapped-host.txt)
before pooling all 24 pairs. In the swapped files, `reference` denotes
the candidate.

The headline merge comparison uses those 24 pairs. Because the two series
differed, we also ran [80 separate Intel pairs](measurements/borrowed-words/x64-merge-confirm.csv)
under the same memory limit. They gave medians of 73.5830 and 71.1305 ms,
a 3.33% reduction with 50 wins. The median pairwise reduction was 2.70%.
This file numbers trials and positions from zero. The first executable
cycles through reference, candidate, candidate, reference. `reference4`
and `refs5` are the same two binaries as `reference` and `blake3` in
the primary series. Times are milliseconds, RSS is KiB and `sha` is
the parent proof digest. Each certificate matched the reference bytes
and passed the separate [v3 verifier](measurements/arm-bytes/x64-host.txt)
identified there as `blake3`. These runs remain separate from the
headline figures.

Earlier measurements include [grouped keys](measurements/grouped-keys/),
[parallel trees](measurements/parallel-trees/), [Intel columns](measurements/columns/)
and [Apple byte tables](measurements/arm-bytes/). Compare builds on the
same runner because host speed varies between sessions.

All 36 measured flat processes finished within five seconds. The slowest
wall times were 1.602 s on Intel and 1.555 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/borrowed-words/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/borrowed-words/m4-host.txt) reported an Apple M4 Pro (Virtual)
with six virtual CPUs and 28 GiB of memory. The harness checked peak RSS
on macOS. Each host used one runner for both builds. The Apple benchmark
commit adds the temporary job definition to the tested prover sources.

The harness alternates which build goes first. The votes cycle through
heights 10, 11, 11 and 10. Inputs were signed before the timed trials.
Both builds receive the same inputs. A separate verifier process checks
each output with the same verifier implementation. The parent timer
includes child checks and the recursive proof, starting from two saved
certificates. Process wall time includes startup, I/O, setup, self-check
and exit. Peak memory is the largest RSS among the processes for that build and workload. These runs
measure two specific votes. They cannot establish worst-case latency.

## Check or reproduce

From `pq-fat-pointer/engine`, run
`python3 check-blake3.py --paired measurements/borrowed-words --pool-swapped` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=d4fa0fce
    if [ "$name" = blake3 ]; then rev=974ad96b; fi
    git worktree add --detach "$tmp/src-$name" "$rev"
    (cd "$tmp/src-$name/pq-fat-pointer/engine"
     ./setup.sh
     cargo build --locked --profile release-lto --bin crosslink-engine
     cp target/release-lto/crosslink-engine "$tmp/$name")
done
cp measurements/blake3/full.sha256 "$tmp/"
cargo build --locked --release --manifest-path ../statement/Cargo.toml --example fixture
for h in 10 11; do
    stem="$tmp/h$h"
    ../statement/target/release/examples/fixture 1024 "$stem.batch" "$stem.public" "$h"
    (cd ../lean && cargo run --locked --release -- check "$stem.batch")
    "$tmp/reference" flat prove "$stem.batch" "$stem.proof"
    "$tmp/reference" flat verify "$stem.public" "$stem.proof"
done
for kind in flat merge; do
    python3 bench-full-pairs.py "$kind" "$tmp" "$tmp/$kind.csv" \
        "$tmp/reference" "$tmp/blake3" --trials 12
    if [ "$(uname -m)" = x86_64 ]; then
        python3 bench-full-pairs.py "$kind" "$tmp" "$tmp/swapped-$kind.csv" \
            "$tmp/blake3" "$tmp/reference" --trials 12
    fi
done
for name in reference blake3; do
    git worktree remove "$tmp/src-$name"
done
printf 'Benchmark logs and proofs are in %s\n' "$tmp"
```

The [formal check](../formal/README.md) uses official Lean 4.35.0 for the
fresh source build, local kernel replay, import replay and executable
agreement tests. The axiom audit covers 2,443 declarations across 39 modules.
The [security notes](../formal/SECURITY.md) describe the remaining gaps.
