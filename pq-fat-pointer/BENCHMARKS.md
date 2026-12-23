# Measurements

**Historical results.** See the [BLAKE3-only engine](engine/BLAKE3.md) for current
full-size results, methodology and commands, and [ARM64.md](engine/ARM64.md)
for the physical Apple M4 Max with GPU Merkle hashing. The timing and
proof-format details below refer to earlier builds.

## Single non-recursive proof for 1,024 BLINCS-128 signatures

**All 10 flat proofs finished within 5 seconds**, including process startup,
self-verification, writing the proof and exit. Median wall time was **2.48 s**.
The slowest was **3.30 s**. The two votes used the same deterministic test
roster at different heights. All 1,024 members signed each precommit with
the original BLAKE3-based scheme. Both batches passed native verification
before the timed runs.

| Workload | Fresh runs | Prove | Process wall | Separate verify | Proof bytes | Maximum prover RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [Height 10](measurements/flat-1024-h10-e6ab2dd0.txt) | 5 | 2.4545 s | 2.49 s | 14.278 ms | 446,032 | 4,530,752 KiB |
| [Height 11](measurements/flat-1024-h11-e6ab2dd0.txt) | 5 | 2.4270 s | 2.46 s | 16.435 ms | 445,744 | 4,530,848 KiB |
| Both heights, one proof per run | 10 | **2.4340 s** | **2.48 s** | **16.089 ms** | 445,744–446,032 | **4.32 GiB** |
| [2-to-1 recursive merge](measurements/merge-2x1024-e6ab2dd0.txt) | 10 | **364.764 ms** | **445 ms** | **23.367 ms** | 520,922 | **733.2 MiB** |

Times are medians of the individual runs. The pooled flat row includes all
ten observations. GNU time reports wall time in hundredths of a second.
The merge starts with both full proofs already available.

The [flat prover](engine/FLAT.md) starts timing at the in-memory batch and
stops after serializing the proof. Each run checks 574,464 BLAKE3 calls
and the signature wiring. Median times for preparation, commitment,
hash arithmetic, wiring and opening were 115, 740, 959, 105 and 515 ms
respectively. The medians of individual stages need not add to the median
total. The proof discloses 53,248 bytes of keys and stakes and 81,920 bytes
of path metadata. The verifier reconstructs the roster commitment and
wiring. Every height-10 proof matched the [saved certificate](engine/tests/vectors/flat-1024.proof)
for the [public statement](lean/tests/vectors/packed-1024.public).

## Recursive merge of two complete fat pointers

Each [merge](https://github.com/ShieldedLabs/crosslink_monolith/blob/26086f97acc719ff3c36dc79ef7d9caba96d808e/pq-fat-pointer/engine/MERGE.md) checks the two input proofs and proves their
WHIR openings in one leanVM execution. It covers 2,048 signatures across
two votes. Parent proving ranged from 356.617 to 381.507 ms. Process wall
time ranged from 0.43 to 0.47 s, including guest setup and self-verification.
The separate verifier received only the parent and both ordered public
statements. Its median time including guest setup and input reads was
86.984 ms. The certificate includes a public reduction for each vote.
This is one level of recursion.

## How the full-size runs were measured

The release build at `e6ab2dd0` used Rust 1.99.1, native CPU flags, the
default thread count and WHIR profile 1. The Linux KVM guest exposed
16 vCPUs on an Intel Core i7-13700HX. GNU time recorded peak resident
memory. An 8 GiB virtual address-space limit applied to each prover and
verifier. The host had more physical RAM. These runs on two fixtures
do not establish a worst-case deadline on other votes or machines.

Each sample used a fresh process, including the first run. Every prover
checked its own output. A second process verified each proof using only
public inputs and the certificate. The verification column measures
that second process after input reads and any guest setup. Prover wall
time includes startup, I/O and the self-check. It excludes signing, Rust
compilation, network transport and the second verification. All repeats
for a given input matched byte for byte. An independently built verifier
from `a1b41742` also accepted all three distinct certificates. The current
verifier rejected both flat proofs against the other height. It rejected
the parent with reversed or repeated public statements. The raw logs
retain input and output SHA-256 hashes with normalized filenames.

The [reproduction commands](https://github.com/ShieldedLabs/crosslink_monolith/blob/26086f97acc719ff3c36dc79ef7d9caba96d808e/pq-fat-pointer/engine/MERGE.md#reproduce-the-two-vote-benchmark)
generate both signed inputs and run the same benchmarks. The
[check log](measurements/checks-e6ab2dd0.txt) records the official Lean
kernel replay and Rust agreement tests for this build. The
[formal results](formal/SECURITY.md) establish specific properties of
the models. End-to-end soundness of the deployed prover and verifier
remains open.

The measurements below describe separate research backends. Unless
specified otherwise, they used a single run on the same 16-vCPU VM,
the local CPU flags and leanVM log inverse rate 1. Proving includes
witness generation, sequential child proofs and their verification
after program initialization. Verification runs separately with the
program initialized.

## Recursive proof for 1,024 BLINCS-128 signatures with BLAKE3

The batch prover took **189.3120 s warm** to produce one independently
verified quorum proof, 6.08× faster than the earlier packed run on the
same input. All 1,024 seats signed. The [public statement](lean/tests/vectors/packed-1024.public)
is byte-for-byte identical for both guests. Each requires its own verifier.

| Recursive prover | Warm | Cold | Root bytes | Warm verify | Peak RSS |
|---|---:|---:|---:|---:|---:|
| Packed | 1,151.5376 s | 1,151.9463 s | 336,112 | 18.30 ms | 4.32 GiB |
| Batch | 189.3120 s | 189.6873 s | 328,528 | 19.49 ms | 4.11 GiB |

[Batch log](measurements/batch-1024.txt) and [root proof](lean/tests/vectors/batch-1024.proof).
One release run with sequential jobs. The five fresh verifier processes
took a median 19.494 ms warm (18.461–20.633 ms) and 416.5 ms cold.
Fixture generation and the preliminary native signature check are separate.
The 8 GiB limit was not enforced.

| Stage | Votes per job | Jobs | Mean | Slowest | Sum |
|---|---:|---:|---:|---:|---:|
| Leaf | 8 | 128 | 0.884 s | 1.083 s | 113.19 s |
| Binary merge | 16 | 64 | 0.678 s | 0.835 s | 43.37 s |
| Eight-way merge | 128 | 8 | 2.066 s | 2.231 s | 16.52 s |
| Eight-way root | 1,024 | 1 | 2.826 s | 2.826 s | 2.83 s |

Each job includes its self-check. Another 13.403 s outside these timers
includes witness preparation. Sharing a compression proof across eight
seats reduces leaf VM steps from 1,000,501,999 to 119,396,991. The 73
merges take another 49,718,684 steps. The recorded jobs alone have a
6.937 s critical path even with unlimited parallelism. Assigning each
128-seat subtree to one worker gives 25.943 s including the root job.
Both estimates omit preparation, startup, transport and coordination.
This tree misses the five-second target even under these assumptions.

Reproduce from this directory with the deterministic public test fixture.

```sh
cargo run --release --manifest-path statement/Cargo.toml --example fixture -- 1024 /tmp/pq-1024.batch /tmp/pq-1024.public
python3 measurements/packed_tree.py < measurements/batch-1024.txt
cd lean
cargo build --locked --release
target/release/crosslink-lean batch check /tmp/pq-1024.batch
target/release/crosslink-lean batch prove /tmp/pq-1024.batch /tmp/batch-1024.proof
target/release/crosslink-lean batch verify /tmp/pq-1024.public /tmp/batch-1024.proof
target/release/crosslink-lean batch verify tests/vectors/packed-1024.public tests/vectors/batch-1024.proof
```

### Native throughput on the same signatures

[Raw log](measurements/engine-1024.txt) and [commands](https://github.com/ShieldedLabs/crosslink_monolith/blob/8f72dc0710c45089d05ab34e42bde633ee6a7443/pq-fat-pointer/engine/README.md#throughput-across-1024-signatures).
Each method made one sequential pass, direct first. Every eight signatures
form a separate local roster with its own commitment, bitmap and quorum.
The warm loop proves and immediately verifies all 128 groups. These are
independent proofs. Neither run certifies the original roster as a whole.

| Method | Warm | Cold | Signatures/s | Median self-check | Total bytes | Peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| Direct | 35.9841 s | 36.0590 s | 28.46 | 12.04 ms | 76,510,720 | 510 MiB |
| Hybrid GKR | 36.0847 s | 36.1684 s | 28.38 | 11.08 ms | 40,292,672 | 512 MiB |

GKR cuts total proof bytes by 47.3%. The elapsed times differ by 0.28%,
too little to establish a speed advantage from a single pass. Neither
time includes a recursive merge.

## Native BLAKE3 in the execution proof

[Raw results](measurements/engine-small.txt) from the [single-commitment
experiment](engine/README.md). Original BLINCS-128 signatures, ordered
roster, bitmap and quorum use the same test fixtures as the recursive
batch guest. The new verifier runs in Rust. Both methods share the
call-axis sumcheck. GKR adds a product layer and a wiring layer.

The two- and four-seat rows are single runs. Eight-seat figures use
seven alternating pairs, median times and maximum peak RSS. Warm
proving includes witness generation and the immediate self-check.
Verification is a separate process timed after initialization.

| Seats | Reduction | Warm prove | Proof bytes | Verify | Peak RSS |
|---:|---|---:|---:|---:|---:|
| 2 | Direct | 0.1291 s | 556,608 | 10.23 ms | 181 MiB |
| 2 | GKR | 0.1352 s | 273,720 | 10.91 ms | 180 MiB |
| 4 | Direct | 0.1891 s | 554,320 | 10.78 ms | 273 MiB |
| 4 | GKR | 0.1847 s | 272,136 | 10.11 ms | 272 MiB |
| 8 | Direct | 0.2772 s | 598,112 | 10.82 ms | 443 MiB |
| 8 | GKR | 0.2698 s | 315,704 | 9.89 ms | 443 MiB |

Eight-seat direct and GKR warm ranges were 0.2661–0.2909 s and
0.2640–0.2738 s. Excluding the immediate self-check, the medians were
0.2640 and 0.2583 s. Cold medians were 0.3458 and 0.3384 s. The clear
advantage of GKR is its 47.2% smaller proof. The timing ranges overlap.

Both methods take 192,509 guest steps and commit 7,910,912 words.
The GKR median is 3.62× faster than the shared-proof guest below
and 29.6× faster than the paired packed baseline. This comparison
includes a specialized leaf program with no child-proof verifier.
The native formats support up to eight seats and cannot yet be joined
by the existing recursive guest. The full throughput run above uses
these formats independently.

At 29.65 signatures/s the measured GKR throughput is about 20.7× below
the earlier upstream XMSS benchmark. The comparison uses different
batch sizes, signature schemes, proof settings and public statements.
It does not establish full-tree throughput or a five-second latency.

## Shared BLAKE3 proof for up to eight seats

[Paired runs](measurements/batch-small.txt) alternate the two guests
on identical original eight-signature BLINCS-128 fixtures. The eight-seat
rows report medians of the three labelled passes and maximum peak RSS.
Two and four seats are single runs. The VM self-check is included in
proving time. A separate process verifies each output.

| Guest | Seats | Warm prove | Cold prove | Root bytes | Warm verify | Peak RSS |
|---|---:|---:|---:|---:|---:|---:|
| batch | 2 | 0.6617 s | 1.0343 s | 297,000 | 13.99 ms | 1.07 GiB |
| batch | 4 | 0.7341 s | 1.1350 s | 299,384 | 13.18 ms | 1.10 GiB |
| packed | 8 | 7.9842 s | 8.3834 s | 315,488 | 17.74 ms | 2.94 GiB |
| batch | 8 | 0.9757 s | 1.3597 s | 342,864 | 13.57 ms | 1.73 GiB |

Batching improves warm eight-signature proving time by 8.18× and
increases root size by 8.7%. The [profile](measurements/batch-profile.txt)
counts 933,181 VM steps. The 258,931 multiplications fit below the
262,144-row table threshold. A single leaf covers all eight signatures,
4,488 vote and signature compressions and 15 roster hashes plus a spare
row. The guest still verifies the inner BLAKE3 proof.

At 8.2 signatures/s the leaf throughput is about 75× behind the earlier
upstream XMSS result of 1,300 in 2.12 s. This compares different
signature schemes, batch sizes, statements and rates. The eight-seat
test includes no merge of child VM proofs.

### Real recursive merges on the eight-seat fixture

Each final join used the same eight signers. Workers first proved
individual votes, then combined them into groups of one, two or four
as needed. Each row times the final join alone, including verification
of children, excluding its own self-check. Peak RSS is for that join.

| Children | VM steps | Join | Root bytes | Separate verify | Peak RSS |
|---:|---:|---:|---:|---:|---:|
| 2 | 491,344 | 0.6985 s | 295,544 | 19.17 ms | 1.00 GiB |
| 4 | 943,111 | 1.0625 s | 339,136 | 19.51 ms | 1.67 GiB |
| 8 | 2,031,648 | 2.0900 s | 366,040 | 19.53 ms | 3.43 GiB |

For 128 parallel eight-seat leaves, a five-second budget leaves 4.0243 s
for all merges, transfer and coordination at the measured median leaf
time. Seven binary rounds would need to average under 575 ms each with
zero network costs. The two-child runs ranged from 0.562 to 0.699 s
before self-checks. Child proof shapes affect the timings. The full batch run above uses
one binary and two eight-way merge levels.

## Packed BLAKE3 with one recursive proof

All of these runs use original BLINCS-128 keys and signatures. Each
proof verifies against the public statement alone. The [small runs](measurements/packed-small.txt)
used a separate verifier process for each root. The two-vote run checks
both signers in one execution. Four votes exercise a binary recursive
merge and 16 exercise an eight-way merge.

| Votes | Warm prove | Cold prove | Root bytes | Warm verify | Peak RSS |
|---:|---:|---:|---:|---:|---:|
| 1 | 0.9166 s | 1.3427 s | 330,016 | 13.37 ms | 1.51 GiB |
| 2 | 1.7860 s | 2.1814 s | 343,864 | 14.97 ms | 2.87 GiB |
| 4 | 4.1157 s | 4.5467 s | 301,800 | 18.48 ms | 2.94 GiB |
| 16 | 16.8519 s | 17.2818 s | 327,280 | 19.23 ms | 4.04 GiB |
| 1,024 | 1,151.5376 s | 1,151.9463 s | 336,112 | 18.30 ms | 4.32 GiB |

The single-vote speedup over the reference circuit was 11.4×.
The two-vote speedup was 12.4×. The reference pair had a smaller
root and used a separate recursive merge.

A [one-vote profile](measurements/packed-guest-profile.txt) counted 969,352
VM steps. Absorbing folded values into the transcript used 178,561 steps,
evaluating full adders used 139,776 and binding input and output words
to the folded columns used 117,313 in the inner loop alone. These are
instruction counts. Individual VM instructions have different proving
costs. In particular each Keccak operation has its own proof work.

### Full 1,024-signature run

The [full log](measurements/packed-1024.txt) records 512 leaf proofs and
73 recursive merges. All 1,024 entries signed. This run includes the
original 574,464 signature and vote-binding calls, plus padding, roster
hashes, stake checks and the entire tree. The saved [proof](lean/tests/vectors/packed-1024.proof)
and [statement](lean/tests/vectors/packed-1024.public) are sufficient for
verification. The statement must match the vote and roster expected by
the verifier. The test batch SHA-256 was
`f80e855c744a30cc27fff8b0c5a4189ebd9b6b3f26a5f4cc999902555195812c`.

| Signatures covered per job | Jobs | Mean per job | Slowest | Sum |
|---:|---:|---:|---:|---:|
| 2 | 512 | 1.746 s | 2.323 s | 893.83 s |
| 16 | 64 | 3.054 s | 3.572 s | 195.49 s |
| 128 | 8 | 2.396 s | 2.616 s | 19.17 s |
| 1,024 | 1 | 3.314 s | 3.314 s | 3.31 s |

These job times include the immediate self-check after each VM proof.
The remaining 39.74 s includes preparation of BLAKE3 witnesses and inner
proofs. To recompute this breakdown, run
`python3 measurements/packed_tree.py < measurements/packed-1024.txt`.

Using the logged job times, assigning one 128-position subtree to each
of eight machines and merging their results would take about 147.45 s.
Even with one worker per leaf the longest dependency path totals 11.53 s.
Both estimates exclude witness preparation, startup, transport and
coordination. Only sequential proving was measured. The target of five
seconds remains unmet.

The full benchmark ran alongside some low-priority compilation and tests.
All timings above predate host changes that reuse padded rows, skip
unused per-record hashes and fold columns in parallel. These changes
leave guest bytecode unchanged. The final build reproduced the two-seat
proof byte for byte and verified the 1,024-seat proof. No speedup from
those host changes is assumed.

## Reference BLAKE3 circuit

| BLINCS-128 votes | Prove | Cold prove | Root bytes | Verify | Peak RSS |
|---|---:|---:|---:|---:|---:|
| 1 | 10.42 s | 10.87 s | 335,752 | 18.12 ms | 2.84 GiB |
| 2 | 22.15 s | 22.59 s | 314,544 | 18.42 ms | 2.85 GiB |

One vote used five compression proofs of 1,926,734 VM steps each and
a 1,492,970-step recursive signature proof. The pair added a 642,263-step
merge. A 1,024-signature batch passed native validation. The reference guest was
only timed on one and two signatures. The five-second target is unmet.

The same machine ran upstream leanVM 029b584 with
`cargo leanvm-bench aggregate --xmss 1300 --log-inv-rate 2 --repeat 1`
in 2.12 s (1,105,620 VM steps, 252.5 KiB, 15.065 ms verification,
5.182 GiB peak). This uses the native Keccak instruction and a different
signature and public statement.

## Experimental Keccak variant, 1,024 signatures

Both runs prove all 1,024 distinct entries and merge them recursively to
one certificate on the same 16-vCPU i7-13700HX guest. All votes are for
the same precommit. Stakes run from 1,024 down to 1. All are positive and
all sign, so the signed stake is the full 524,800. The guest requires every
entry to verify and the external verifier requires the full bitmap.
This specializes the quorum predicate to full participation.

| Schedule | Warm prove | Cold prove | Peak RSS | Root bytes | Warm verify |
|---|---:|---:|---:|---:|---:|
| [16 groups of 64 → 4 → 1](measurements/keccak-64.txt) | 46.69 s | 47.07 s | 3.96 GiB | 351,488 | 18.45 ms |
| [32 groups of 32 → 8 → 1](measurements/keccak-32.txt) | 52.67 s | 53.06 s | 3.51 GiB | 365,464 | 22.48 ms |

Times are one run per shape, with sequential proof jobs and internal CPU
parallelism. The CLI reads and validates the batch, constructs witnesses,
proves and verifies every intermediate and final proof. Warm time excludes
one-time prover initialization and zkDSL compilation. Separate verifier
processes loaded the 238-byte public statement and one proof. Cold verification
took 0.42 and 0.55 seconds respectively. Both public files matched the
independent fixture builder byte for byte.

The first run used 39,052,046 VM steps. Its 16 signature proofs consumed
40.85 s and the five merges consumed 5.67 s including per-job verification.
The second run used 43,701,739 VM steps, 41.15 s on signature proofs and
11.34 s on merges. The smaller batches saved little hashing time and
needed four extra merges.

### Parallel estimate

For every group of four leaves, take the longest leaf time and add its
parent time. Take the longest of those paths and add the root time.
Each job time is the recorded prove time plus its verification. This
gives **4.93 s for 16 workers** or **4.75 s for 32 workers**. Each worker
would need the performance of this entire machine. Both are optimistic
models that omit initialization, witness preparation outside the job timer,
scheduling, networking, contention and machine variability. Neither is a
measured five-second result. For the 64-signature layout, ten such workers would need **at least
5.63 seconds** at these speeds. Even a perfect split of the 45.44 seconds
of work below the root takes 4.54 seconds. The final 1.08-second root
job must wait for all of it. This bound applies to this measured tree.

### Scope

The independent signer generated 1,024 genuine keys and signatures in
74.99 s on 15 threads. Independent scalar validation took 25.73 ms on
eight threads. Both are excluded. The test batch SHA-256 is
`64150d6d5d2b2dd7167f16be2678eeb412bb9236d019480d15025978685664e6`.
Regenerate with the [benchmark instructions](README.md#keccak-benchmark).

There are 574,464 signature-related Keccak invocations, including one
public-key-specific vote hash per entry. The benchmark changes the roster
hash as well, and uses an all-signers predicate. It is a measurement of
BLINCS-style verification with an existing accelerated hash. The voting
keys, signatures, roster commitment and benchmark proof are incompatible
with the BLAKE3 path.

## Optimized WOTS and separate workers

The optimized guest uses one checked digit to control both the rank
update and the WOTS chain. Each bucket tracks its position and count as
one address with radix 65. Since each count is at most 64, the terminal
address uniquely determines both values. Only selected digits access
Pascal coefficients. Byte lookups reconstruct both limbs of each digest
and the four independently bounded rank powers. Direct guest tests mutate
ranks, swap digits while preserving counts and change signature paths.

The 64-vote leaf went from 2,151,141 VM steps to 927,266 after the digit
change and 774,353 after byte packing. This made larger leaves practical.
The [optimized run](measurements/keccak-optimized-128.txt) proved the same
1,024 votes in **16.53 s** warm (16.91 s cold), down from 46.69 s.
Peak RSS was 3.49 GiB. Eight consecutive proofs each covered 128 votes,
then one proof verified all eight. The 363,560-byte root verified in
18.26 ms in a separate process. The saved proof uses this bytecode.
Earlier logs above are historical. Reproduce the current schedule with
`keccak prove /tmp/k.batch 1024 128 8 /tmp/k128`.

[Separate worker runs](measurements/keccak-workers.txt) produced the same
root bytes. The longest of eight jobs took 2.131 s warm, followed by
2.187 s for the root, projecting 4.318 s on eight equal, initialized
machines with zero transfer time. With process startup this rises to
5.231 s. Each worker sends about 341 kB. All jobs were measured sequentially
on one machine. The network and simultaneous eight-machine latency are
unmeasured. This is a Keccak-only result.

## Native BLAKE3 with original BLINCS-128 signatures

[Single runs](measurements/native-blake3.txt) include the recursive vote
tree, public call table and external compression proofs for the first two
rows. Verification uses a separate invocation. The last row isolates the
hash component and sums the time spent inside its prove and verify calls.

| Scope | Prove | Verify | Bytes | Peak RSS |
|---|---:|---:|---:|---:|
| 1 vote | 0.4382 s | 17.43 ms | 835,712 | 695 MiB |
| 2 votes | 1.4413 s | 24.41 ms | 1,365,692 | 1,066 MiB |
| Hashes only for 1,024 votes | 15.1655 s | 2.3472 s | 337,735,384 | 191 MiB |

The pair spent 58.30 ms on compression proofs, about 694 ms on two vote
leaves and 641 ms on the recursive merge. Batching many votes per leaf
and increasing merge fan-in are priorities. The default recursive pair
took 22.15 s and had a much smaller 314,544-byte proof.

The hash-only run prepared 574,464 calls in 0.6678 s, then proved and
verified 561 batches sequentially, discarding each proof after verification.
The byte count combines 255,012,568 proof bytes and 82,722,816 table
bytes before framing. This omits recursive vote proving, the vote root
and the cost of holding a complete certificate. At this throughput even
the compression stage alone requires over 3× the single-host throughput
to finish within five seconds. The packed guest above verifies the native
component in-circuit using a separate transcript.
