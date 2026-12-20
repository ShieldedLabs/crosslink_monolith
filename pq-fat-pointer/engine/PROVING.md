# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Grouped key checks and recursive authentication

The reference is `6807199d`. The measured build is `c448c5e9`.
Each workload used 24 fresh processes per build on Intel and 12 on Apple. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/grouped-keys/x64-flat.csv) | 1.50120 s | **1.49980 s** | 0.09% | 14/24 | 1.5367 s | 8.731 ms | 4.353 GiB |
| [Intel merge](measurements/grouped-keys/x64-merge.csv) | 76.3930 ms | **72.4905 ms** | 5.11% | 21/24 | 91.753 ms | 14.628 ms | 219.6 MiB |
| [Apple flat](measurements/grouped-keys/m4-flat.csv) | 1.51840 s | **1.51715 s** | 0.08% | 6/12 | 1.5578 s | 4.705 ms | 4.225 GiB |
| [Apple merge](measurements/grouped-keys/m4-merge.csv) | 63.6815 ms | **56.5535 ms** | 11.19% | 11/12 | 70.068 ms | 8.614 ms | 153.5 MiB |

### What changed

For each signature, the [wiring verifier](src/flat/wiring.rs) adds the
weights of rows that share a public key and multiplies by its four words
once. It still checks a distinct vote key separately. A copied salt
keeps its own source. A single mask records contiguous writes and
preserves the collision flag. The Lean proofs cover
[the shared key sum](../formal/GroupedWiring.lean) and
[the mask update](../formal/WireGuard.lean), including nonempty masks.
The Rust tests compare the optimized verifier with the dense schedule.

The [parent prover](src/flat/recursion.rs) keeps the original BLAKE3
calls in each tree and builds an index in transcript order. This avoids
copying every call into two intermediate vectors. The
[GKR prover](src/gkr.rs) specializes the one-lane and 64-lane folds,
pairs adjacent field products and reduces each accumulated product sum
once per round. The same verifier equations and proof layout apply.

On Intel the candidate won 21 of 24 merge pairs. On Apple it won 11
of 12, with a median paired saving of 10.34%. Both the child checks
and the remaining opening ran faster on this Apple runner. These
measurements cover the combined build. They do not isolate each
change. The Apple flat and merge coefficients of variation were 2.16%
and 2.30%. Neither host showed a material change in flat proving time.
CircleCI compared `9350bbc5` and `fb246d20` on the same virtual M4 Pro.

### Order control

Intel's first 12 pairs took 1.48840 and 1.48825 s for flat proofs and
75.4255 and 72.5720 ms for merges. Swapping the two executable names
gave 1.50975 and 1.50640 s for [flat proofs](measurements/grouped-keys/x64-swapped-flat.csv)
and 77.9320 and 72.4905 ms for [merges](measurements/grouped-keys/x64-swapped-merge.csv),
in the same build order. The checker verifies the
[executable digests](measurements/grouped-keys/x64-swapped-host.txt)
before pooling all 24 pairs. In the swapped CSVs, `reference` denotes
the candidate. No observations were dropped.

Earlier measurements for [parallel trees](measurements/parallel-trees/),
[Intel columns](measurements/columns/) and [Apple byte tables](measurements/arm-bytes/)
are archived separately. Compare builds within a run because host
speed varies between sessions.

All 36 measured flat processes finished within five seconds. The slowest
wall times were 1.589 s on Intel and 1.608 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Measurement scope

The [Intel Core i7-13700HX](measurements/grouped-keys/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/grouped-keys/m4-host.txt) reported an Apple M4 Pro (Virtual)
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
`python3 check-blake3.py --paired measurements/grouped-keys --pool-swapped` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=6807199d
    if [ "$name" = blake3 ]; then rev=c448c5e9; fi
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
