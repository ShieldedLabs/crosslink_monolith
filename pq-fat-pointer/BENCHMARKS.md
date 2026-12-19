# Measurements

Single runs on a Linux KVM guest exposing 16 vCPUs on an Intel Core
i7-13700HX. Peak RSS was measured with GNU time. The host had more than
8 GiB available. Proving times include witness generation, sequential
child proofs and their verification after program initialization. Verify
times are separate verifier runs with the program initialized. The release
build uses the local CPU and leanVM log inverse rate 1.

| BLINCS-128 votes | Prove | Cold prove | Root bytes | Verify | Peak RSS |
|---|---:|---:|---:|---:|---:|
| 1 | 10.42 s | 10.87 s | 335,752 | 18.12 ms | 2.84 GiB |
| 2 | 22.15 s | 22.59 s | 314,544 | 18.42 ms | 2.85 GiB |

One vote used five compression proofs of 1,926,734 VM steps each and
a 1,492,970-step recursive signature proof. The pair added a 642,263-step
merge. A 1,024-signature batch passed native validation. A full BLAKE3
proof at that size has not been timed. The five-second target is unmet.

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
BLINCS-style verification with an existing accelerated hash. A future
native BLAKE3 prover could have a different cost per hash. The voting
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
to finish within five seconds. Full recursive verification of the native
component remains open.
