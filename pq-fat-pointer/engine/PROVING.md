# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Fewer table updates on ARM64

The reference is `519f2630`. The measured build is `abe1a96d`.
Times are medians of 12 fresh processes per build and workload. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.
The Intel rows are controls. Only the ARM64 implementation changed.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/arm-bytes/x64-flat.csv) | 1.72180 s | **1.57590 s** | control | 12/12 | 1.6100 s | 9.640 ms | 4.349 GiB |
| [Intel merge](measurements/arm-bytes/x64-merge.csv) | 85.6205 ms | **84.5290 ms** | control | 7/12 | 103.836 ms | 15.831 ms | 266.4 MiB |
| [Apple flat](measurements/arm-bytes/m4-flat.csv) | 1.58905 s | **1.52240 s** | 4.19% | 12/12 | 1.5673 s | 5.277 ms | 4.225 GiB |
| [Apple merge](measurements/arm-bytes/m4-merge.csv) | 64.4715 ms | **63.1155 ms** | 2.10% | 12/12 | 78.028 ms | 9.679 ms | 190.2 MiB |

On ARM64, the [first two rounds](../native-blake3/src/sumcheck.rs)
collect the same 80 binary products per 64 calls with ten byte keys.
Eight keys hold the adjacent and diagonal products. Two keys gather the
remaining mixed products. The aligned tables occupy 80 KiB and require
ten updates per gate, down from sixteen. [Lean](../formal/Buckets.lean)
checks the positions of all sixteen mixed bits. Rust compares each group
of four calls against direct products for every choice of its two nibbles.

On the M4 Pro the BLAKE3 phase fell from 817.6 to 747.7 ms. Both workloads
were faster in every pair. The CircleCI build uses the same Rust sources
as `abe1a96d`. Its test-only commit includes the runner configuration.

### Intel control

Intel still uses the [512-gate GFNI routine](../native-blake3/src/sumcheck/columns.rs).
The two x64 executables have identical `.text` sections. Their SHA-256 is
`2201f98d8fcd59bf40bebd08fb5370c0ffb21c97d644dfab24e807af7c7e3e31`.
The apparent 8.47% Intel gain did not reproduce when we swapped
the two executable labels. The medians then differed by 0.76%,
from 1.68955 to 1.67675 s. The merge
medians were 85.3450 and 83.8685 ms. Both series include all trials.

The public Intel row keeps the [original GFNI measurements](measurements/columns/)
of 1.78245 s and 94.1045 ms. The swapped [binary hashes](measurements/arm-bytes/x64-swapped-host.txt),
[flat runs](measurements/arm-bytes/x64-swapped-flat.csv) and
[merges](measurements/arm-bytes/x64-swapped-merge.csv) are included here
to make the effect of host variation visible. In that control, `reference`
is the new build. In the main table it is the earlier build.

### Proof checks

All 24 candidate flat processes in the main table finished within five seconds. The slowest
wall times were 1.718 s on Intel and 1.601 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/arm-bytes/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/arm-bytes/m4-host.txt) reported an Apple M4 Pro (Virtual)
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
`python3 check-blake3.py --paired measurements/arm-bytes` to validate the logs
and recalculate the medians, including the swapped control. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=519f2630
    if [ "$name" = blake3 ]; then rev=abe1a96d; fi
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
agreement tests. The axiom audit covers 2,413 declarations across 39 modules.
The [security notes](../formal/SECURITY.md) describe the remaining gaps.
