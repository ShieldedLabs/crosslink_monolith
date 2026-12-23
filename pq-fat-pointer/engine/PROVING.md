# BLINCS-128 proving measurements

Each flat proof covers all 1,024 BLINCS-128 signatures on one precommit.
Each recursive proof merges two completed flat proofs, one per vote,
with 2,048 signatures in total. The verifier checks each vote, its roster
commitment, its signer bitmap and its stake quorum. The prover uses the
[v3 BLAKE3 protocol](BLAKE3.md), profile 1, on both hosts.

## Whole-cycle comparison on Intel

We ran the BLAKE3-only prover from the start of the cycle (`671d6c4a`)
and the final prover (`0c65eb3a`) side by side, alternating which went
first. The [executable digests](measurements/whir-tiles/x64-cycle-host.txt)
match the [original BLAKE3 build](measurements/blake3/x64-host.txt)
and the [new build](measurements/whir-tiles/x64-host.txt) exactly.
The checkout at measurement time was `c8541abb`, which added results
and the log checker after the prover was built.

| Workload | Start | End | Reduction in median | Faster pairs | Wall, start to end | Separate verify, start to end |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [1,024 signatures](measurements/whir-tiles/x64-cycle-flat.csv) | 1.64225 s | **1.47335 s** | **10.28%** | 12/12 | 1.6777 to 1.5062 s | 10.478 to 7.259 ms |
| [Two full proofs](measurements/whir-tiles/x64-cycle-merge.csv) | 85.1315 ms | **68.9805 ms** | **18.97%** | 12/12 | 104.710 to 84.486 ms | 15.884 to 11.484 ms |

The largest change in the flat test was the BLAKE3 proving stage,
which took 792.00 ms at the start and 657.15 ms at the end. Merge
preparation fell from 19.3985 to 11.8175 ms. Every output had the
expected bytes and verified in a separate process. These 12 pairs
per workload are a separate comparison. The main results below use
the same protocol on Intel and Apple and measure the last change alone.
We did not repeat the whole-cycle comparison on Apple.

## Cache blocks for WHIR encoding on Intel

The reference is `03fed600`. The measured build is `0c65eb3a`.
Each workload used 24 fresh processes per build on Intel and 12 on Apple. The
percentage is the reduction in median proving time on the same runner.
The wall, verification and peak memory figures describe the measured build.

| Workload | Reference | Proving | Saved | Faster pairs | Wall | Separate verify | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| [Intel flat](measurements/whir-tiles/x64-flat.csv) | 1.51650 s | **1.50025 s** | 1.07% | 18/24 | 1.5340 s | 7.096 ms | 4.349 GiB |
| [Intel merge](measurements/whir-tiles/x64-merge.csv) | 70.5575 ms | **69.4690 ms** | 1.54% | 16/24 | 84.602 ms | 12.035 ms | 217.3 MiB |
| [Apple flat](measurements/whir-tiles/m4-flat.csv) | 1.46755 s | **1.47200 s** | -0.30% | 6/12 | 1.5141 s | 3.986 ms | 4.228 GiB |
| [Apple merge](measurements/whir-tiles/m4-merge.csv) | 54.2235 ms | **54.2695 ms** | -0.08% | 7/12 | 66.564 ms | 7.608 ms | 153.8 MiB |

### What changed

The [WHIR encoder](x86-whir.patch) works on smaller blocks on Linux
x86-64 builds with AVX2 and without AVX-512F. It uses a 256 KiB budget
when one gathered pass suffices, leaving cache space for the transform
coefficients and temporary arrays. A larger transform keeps its existing
budget if shrinking the block would force another pass over memory.
The field operations, challenge order, code rate, authentication paths
and proof format are unchanged. All 31 tests in the patched leanVM
commitment crate passed, including comparisons to scalar transforms and
reconstruction of rows for openings.

On Intel, the median final opening stage fell from 253.85 to 243.15 ms
in the flat test. That stage improved in 19 of 24 pairs. The two
medians for the full proof differ by 1.07%. The median reduction within
individual pairs was 0.43%. This is a small overall change.

### Merge replication

Half the Intel trials [exchange the two executable names](measurements/whir-tiles/x64-swapped-merge.csv).
The checker verifies the [two digests](measurements/whir-tiles/x64-swapped-host.txt)
before combining the 12 pairs in each order. In the swapped files,
`reference` denotes the candidate. The two series gave 70.220 versus
69.905 ms and 71.5415 versus 69.3555 ms. Across all 24 pairs, the
reduction in median time was 1.54%. The median of the individual
paired reductions was 3.27%.

An [additional 80 Intel pairs](measurements/whir-tiles/x64-merge-confirm.csv)
gave medians of **72.309 and 70.0805 ms**, a **3.08%** reduction with
56 wins. The median paired reduction was 2.66%. The opening stage took
16.453 and 14.758 ms. The larger series confirmed the direction of
the change. It stays separate from the primary table and supplies
the evidence for a gain above 2% on this workload.

The confirmation used the same executables, inputs and memory limit.
The starting executable cycles through reference, candidate, candidate,
reference. Trials and positions start at zero. The two build labels
match the primary [host record](measurements/whir-tiles/x64-host.txt).
Times are milliseconds, RSS is KiB and `sha` is the parent proof
digest. Every certificate matched the expected bytes and passed the
separate [v3 verifier](measurements/arm-bytes/x64-host.txt) identified
there as `blake3`. Its time appears under `external`.

### Apple control

The macOS schedule is unchanged. CircleCI compared `70ff9e88` and
`a437af8c` on the same virtual M4 Pro. Candidate times had sample
coefficients of variation of 1.42% for flat proofs and 0.83% for
merges. The two flat medians differed by 0.30% and the two merge
medians by under 0.1%. Neither shows a clear change in Apple performance.

Earlier series cover [native verifier arithmetic](measurements/native-field/),
[borrowed words](measurements/borrowed-words/), [grouped keys](measurements/grouped-keys/),
[parallel trees](measurements/parallel-trees/), [Intel columns](measurements/columns/)
and [Apple byte tables](measurements/arm-bytes/). Use the paired builds
within each series to account for changing host speed.

### Proof size and deadline

All 36 measured flat processes finished within five seconds. The slowest
wall times were 1.607 s on Intel and 1.534 s on Apple.
The proofs were **445,680 bytes** for height 10 and **445,264 bytes** for
height 11. The ordered parent was **462,498 bytes**. Every output matched
the [v3 reference](measurements/blake3/full.sha256) byte for byte.

## Risk: a prover slower than the block target time

Proving has a real-time requirement: the recursive proof for one
certificate must take comfortably less than the block target time of
25 seconds. A prover that takes longer uses every core and falls further
behind with each block. Its proofs are less useful the staler they are,
and one machine in that state has no way to catch up by itself. The times
above are for one or two votes. A recursive proof over the whole history
is unbuilt, so its time is unknown.

A slow prover cannot stall the chain or its finality. Nodes check the
signatures that certificates carry, a TFC's hash commits to its parent's
signatures through a digest, and no consensus rule reads a proof. Anyone
can check a proof against its public statement, so one prover that keeps
up is enough for everyone. Flat proofs of different votes are independent,
so several machines can work off a backlog of them in parallel, and
[`merge`](MERGE.md) joins two to eight. Sharing proofs between nodes, and
a node's fallback to fetching signatures when it lacks a current proof,
are plans and unbuilt: every node fetches the signatures. One possible
response to a slow prover is to turn proving off when it takes more than
n seconds for m blocks in a row. It is unbuilt, and nobody has adopted it.

## Measurement scope

The [Intel Core i7-13700HX](measurements/whir-tiles/x64-host.txt) ran in a Linux
guest with 16 virtual CPUs and an 8 GiB process address-space limit.
[CircleCI](measurements/whir-tiles/m4-host.txt) reported an Apple M4 Pro (Virtual)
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
`python3 check-blake3.py --paired measurements/whir-tiles --pool-swapped` to validate the logs
and recalculate the medians. The original v3 rollout data remain available
with `python3 check-blake3.py`. To rebuild the two versions from a full
checkout with Bash, Rust, Python 3.10+ and GNU or BSD time, run the following.

```bash
set -euo pipefail
tmp=$(mktemp -d)
export RUST_MIN_STACK=8388608
for name in reference blake3; do
    rev=03fed600
    if [ "$name" = blake3 ]; then rev=0c65eb3a; fi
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
