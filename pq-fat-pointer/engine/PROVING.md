# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Native verifier arithmetic and grouped wiring

The reference is `739a7ff7`. The measured build is `d14e53b1`.
Each workload used 24 fresh processes per build on Intel and 12 on Apple. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/native-field/x64-flat.csv) | 1.50630 s | **1.50320 s** | 0.21% | 14/24 | 1.5356 s | 7.343 ms | 4.354 GiB |
| [Intel merge](measurements/native-field/x64-merge.csv) | 73.5750 ms | **69.2115 ms** | 5.93% | 21/24 | 84.798 ms | 11.491 ms | 216.9 MiB |
| [Apple flat](measurements/native-field/m4-flat.csv) | 1.48320 s | **1.47865 s** | 0.31% | 7/12 | 1.5218 s | 4.011 ms | 4.228 GiB |
| [Apple merge](measurements/native-field/m4-merge.csv) | 55.6520 ms | **55.1080 ms** | 0.98% | 8/12 | 67.718 ms | 7.672 ms | 153.3 MiB |

### What changed

The [host verifier](host-clmul.patch) uses PCLMULQDQ or PMULL for
carry-less multiplication on targets that enable those instructions.
The extension field, reduction polynomial, proof encoding and checks
are unchanged. This also speeds up the two child checks inside a
recursive proof. The [agreement tests](tests/host_products.rs) cover
all 4,096 monomial pairs, edge values and 4,096 deterministic extension
products. They ran on both machines and also ran with the portable
implementation on Intel.

The [wiring prover](src/flat/links.rs) now computes the contribution
of a low row without a high partner while the row is still in cache.
[GroupedWiring.split_first_round](../formal/GroupedWiring.lean) proves
the same sum belongs in both coefficients. Rust compares the resulting
transcript to the dense 18-column calculation, including partial batches.
The wiring stage fell from 89.35 to 82.25 ms on Intel and from 17.50
to 16.95 ms on Apple. The changes in overall flat proving time are
too small to distinguish from run-to-run variation.

### Replication and verification

On Intel, the first 12 pairs gave 72.223 and 69.188 ms for merging.
[Swapping executable names](measurements/native-field/x64-swapped-merge.csv)
gave 74.559 and 69.375 ms in the same build order. The checker matches
the [executable digests](measurements/native-field/x64-swapped-host.txt)
before pooling. In the swapped files, `reference` denotes the candidate.
The median pairwise merge improvement was 5.13%. The preparation stage,
which includes both child checks, fell from 14.4505 to 12.2600 ms.

CircleCI compared `d1fcffe7` and `70ff9e88` on the same virtual M4 Pro.
Candidate times had sample coefficients of variation of 1.73% for flat
proofs and 1.38% for merges. The change in Apple merge time was under
1%. Both workloads verified faster in all 12 Apple pairs.

| Separate verification | Reference | Measured | Time saved |
| --- | ---: | ---: | ---: |
| Intel flat | 8.744 ms | 7.343 ms | 16.02% |
| Intel merge | 13.776 ms | 11.491 ms | 16.59% |
| Apple flat | 4.6615 ms | 4.011 ms | 13.95% |
| Apple merge | 8.5745 ms | 7.672 ms | 10.53% |

Earlier series include [borrowed words](measurements/borrowed-words/),
[grouped keys](measurements/grouped-keys/), [parallel trees](measurements/parallel-trees/),
[Intel columns](measurements/columns/) and [Apple byte tables](measurements/arm-bytes/).
Use the paired builds within each series to account for host speed variation.

### Proof size and deadline

All 36 measured flat processes finished within five seconds. The slowest
wall times were 1.566 s on Intel and 1.566 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/native-field/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/native-field/m4-host.txt) reported an Apple M4 Pro (Virtual)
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
`python3 check-blake3.py --paired measurements/native-field --pool-swapped` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=739a7ff7
    if [ "$name" = blake3 ]; then rev=d14e53b1; fi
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
agreement tests. The axiom audit covers 2,444 declarations across 39 modules.
The [security notes](../formal/SECURITY.md) describe the remaining gaps.
