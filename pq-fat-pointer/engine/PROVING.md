# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Parallel authentication trees and compact gate sums

The reference is `7b5d37b2`. The measured build is `c092f9be`.
Each workload used 24 fresh processes per build on Intel and 12 on Apple. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/parallel-trees/x64-flat.csv) | 1.55045 s | **1.51190 s** | 2.49% | 19/24 | 1.5465 s | 9.485 ms | 4.353 GiB |
| [Intel merge](measurements/parallel-trees/x64-merge.csv) | 84.4610 ms | **77.2990 ms** | 8.48% | 23/24 | 97.826 ms | 16.353 ms | 222.6 MiB |
| [Apple flat](measurements/parallel-trees/m4-flat.csv) | 1.55415 s | **1.56000 s** | -0.38% | 4/12 | 1.6054 s | 5.166 ms | 4.225 GiB |
| [Apple merge](measurements/parallel-trees/m4-merge.csv) | 63.2660 ms | **61.7470 ms** | 2.40% | 10/12 | 75.913 ms | 9.566 ms | 155.1 MiB |

### What changed

The parent prover builds BLAKE3 blocks with the optimized implementation
from the commitment. The witness generator recomputes all eight output
words. Each [authentication tree](src/flat/recursion/tree.rs) has a
disjoint range of coefficient rows. Workers fill those ranges in
parallel using the original transcript order. After the dense pass,
the parent clears and reuses the same buffer for the link equations.
Peak merge memory fell from 261.2 to 222.6 MiB on Intel and from
190.1 to 155.1 MiB on Apple.

On Intel, the [first four sumcheck rounds](../native-blake3/src/sumcheck/columns.rs)
use four 64-bit masks and a 16-entry table for 260 sums per 64 calls.
The next round shares each weight load between two 16-call differences.
The [wiring pass](src/flat/packing.rs) processes 32 rows at a time to
keep eight unreduced products in registers. Median BLAKE3 time fell
from 688.65 to 663.15 ms and wiring from 94.40 to 89.45 ms.

The Apple flat path keeps the [ARM64 byte tables](measurements/arm-bytes/).
Its 0.38% increase is small compared with the 2.36% sample coefficient
of variation. The Apple parent was faster in ten of twelve pairs.
CircleCI tested `4c2d7844` and `9350bbc5`. Those commits add the job
definition to the same prover sources as the two builds above.

### Order control

The first twelve Intel pairs gave medians of 1.53175 and 1.49715 s
for flat proofs and 83.247 and 78.701 ms for merges. For a second
series we exchanged the names of the same two executables. The
[second flat series](measurements/parallel-trees/x64-swapped-flat.csv)
gave 1.5684 and 1.5139 s and the
[second merge series](measurements/parallel-trees/x64-swapped-merge.csv)
gave 85.7735 and 75.9685 ms in the same build order. The checker matches
the [executable digests](measurements/parallel-trees/x64-swapped-host.txt)
before pooling both series. In those second CSVs, `reference` denotes
the candidate. No observations were dropped.

The earlier [Intel column](measurements/columns/) and
[Apple byte-table](measurements/arm-bytes/) experiments are archived
separately. Host speed varied between experiments. The percentages
above compare interleaved runs within this experiment.

All 36 measured flat processes finished within five seconds. The slowest
wall times were 1.705 s on Intel and 1.669 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/parallel-trees/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/parallel-trees/m4-host.txt) reported an Apple M4 Pro (Virtual)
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
`python3 check-blake3.py --paired measurements/parallel-trees --pool-swapped` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=7b5d37b2
    if [ "$name" = blake3 ]; then rev=c092f9be; fi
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
agreement tests. The axiom audit covers 2,424 declarations across 39 modules.
The [security notes](../formal/SECURITY.md) describe the remaining gaps.
