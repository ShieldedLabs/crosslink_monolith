# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Four rounds in a single pass on GFNI CPUs

The reference is `671d6c4a`. The measured build is `6f64d820`.
Times are medians of 12 fresh processes per build and workload. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/columns/x64-flat.csv) | 1.93190 s | **1.78245 s** | 7.74% | 12/12 | 1.8248 s | 11.525 ms | 4.349 GiB |
| [Intel merge](measurements/columns/x64-merge.csv) | 98.5570 ms | **94.1045 ms** | 4.52% | 9/12 | 114.853 ms | 18.061 ms | 263.2 MiB |
| [Apple flat](measurements/columns/m4-flat.csv) | 1.61810 s | **1.60940 s** | 0.54% | 4/12 | 1.6609 s | 5.158 ms | 4.224 GiB |
| [Apple merge](measurements/columns/m4-merge.csv) | 66.0720 ms | **65.6400 ms** | 0.65% | 9/12 | 80.990 ms | 9.772 ms | 189.5 MiB |

On Intel, the [column routine](../native-blake3/src/sumcheck/columns.rs)
collects binary products for four sumcheck rounds in one pass through
512-gate tiles. It uses leanVM’s GFNI BitFold kernel. The prover waits for
the relevant challenges before interpolating the stored sums. Median time
in the BLAKE3 phase fell from 943.5 to 816.1 ms. The slow first reference
trial (2.9126 s) is included. All twelve flat pairs favored the change.

The M4 keeps its ordered histogram implementation. Both differences there
were under 1% and within the variation across runs. The Apple reference
commit `331494b8` has the same prover sources as `671d6c4a`.
The [Lean lemmas](../formal/Buckets.lean) cover bit placement and
interpolation. Rust tests compare the two implementations over independent
weights, partial planes and both endpoints of each challenge.

All 24 measured flat processes finished within five seconds. The slowest
wall times were 1.914 s on Intel and 1.702 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/columns/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/columns/m4-host.txt) reported an Apple M4 Pro (Virtual)
with six virtual CPUs and 28 GiB of memory. The harness checked peak RSS
on macOS. Each host used one runner for both builds. The Apple benchmark
commit adds the temporary job definition to the tested prover sources.

The harness alternates which build goes first. The votes cycle through
heights 10, 11, 11 and 10. Inputs were signed before the timed trials.
Both builds receive the same inputs. A separate verifier process checks
each output with the same verifier implementation. The parent timer
includes child checks and the recursive proof, starting from two saved
certificates. Process wall time includes startup, I/O, setup, self-check
and exit. Peak memory is the largest RSS over the twelve runs. These runs
measure two specific votes. They cannot establish worst-case latency.

## Check or reproduce

From `pq-fat-pointer/engine`, run
`python3 check-blake3.py --paired measurements/columns` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=671d6c4a
    if [ "$name" = blake3 ]; then rev=6f64d820; fi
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
done
for name in reference blake3; do
    git worktree remove "$tmp/src-$name"
done
printf 'Benchmark logs and proofs are in %s\n' "$tmp"
```

The [formal check](../formal/README.md) uses official Lean 4.35.0 for the
fresh source build, local kernel replay, import replay and executable
agreement tests. The axiom audit covers 2,409 declarations across 39 modules.
The [security notes](../formal/SECURITY.md) describe the remaining gaps.
