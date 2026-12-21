# ARM64 prover measurements

## Physical Apple M4 Max

A MacBook Pro with an Apple M4 Max (12 performance and 4 efficiency
cores, 40 GPU cores, 128 GiB), macOS 27.0, Rust 1.100.1. The branch at
`7cde509b` is the original; the measured build is the commit that adds this
section. Both proofs cover 1,024 BLINCS-128 signatures on precommits at heights 10 and
11 with the deterministic public test keys; the merge joins the two. Every
proof below is byte for byte the certificate the original produced, and the
original's verifier accepted all of them in separate processes and rejected
the swapped heights and the reversed statements.

The prescribed harness ran five passes per build: ten fresh flat proofs,
five processes of three proofs each (ten warm), ten fresh merges and
fifteen merges in processes of three. The original was run twice, once
built as prescribed with `cargo build --release` at the start of the
session, and once with its `release-lto` profile directly before the final
build, so that pair shares the machine's thermal state. Medians:

| Build | Fresh prove | Warm prove | Fresh process | Fresh merge | Warm merge |
| --- | ---: | ---: | ---: | ---: | ---: |
| Original, `release` ([flat](measurements/m4max/original-release-flat.csv), [merge](measurements/m4max/original-release-merge.csv)) | 0.823 s | 0.820 s | 0.837 s | 55.1 ms | 45.7 ms |
| Original, `release-lto` ([flat](measurements/m4max/original-lto-flat.csv), [merge](measurements/m4max/original-lto-merge.csv)) | 0.738 s | 0.704 s | 0.779 s | 46.9 ms | 30.2 ms |
| GPU hashing and LTO, `release` | 0.697 s | 0.639 s | 0.741 s | 46.5 ms | 31.6 ms |
| **Final, `release`, with the matrix unit** ([flat](measurements/m4max/final-flat.csv), [merge](measurements/m4max/final-merge.csv)) | **0.601 s** | **0.541 s** | **0.643 s** | 44.9 ms | 33.0 ms |

Eight interleaved fresh runs on the height-10 batch, alternating order, put
the GPU-and-LTO build at 0.686 s against 0.838 s for the prescribed original
build and 0.743 s for its LTO build, winning all eight pairs against each;
six more put the matrix-unit build at 0.564 s against 0.630 s for the
GPU-and-LTO build, six of six, and the gate-storage prefault 1.2% ahead of
the build before it, five of six. In all the proof is 27% faster than the
prescribed original build and 19% faster than its LTO build. The machine
ran slower late in the session than early (the LTO original took 0.69 s in
its first runs), so compare builds within one run, not across rows of the
table. The merge's fresh time is unchanged by design, and its warm time is
within the noise of the original LTO build: its commitments are small.

All 20 fresh flat processes and all 10 warm proofs finished far inside the
five-second limit; the slowest fresh process took 0.866 s.
Peak resident memory was 4.36 GiB for a fresh flat proof and 4.50 GiB for a
process proving three in a row, under the 8 GiB limit. Separate
verification takes 2.98 ms for a flat proof and 5.37 ms for a merge, about
10 and 12 ms as whole processes.
The flat proofs are 445,680 and 445,264 bytes and the parent 462,498 bytes,
unchanged, and every one is byte for byte the original build's.

### What changed

* **Fat link-time optimization in the release profile.** The `release`
  profile now has `lto = "fat"` and one codegen unit, the former
  `release-lto` settings, which the prescribed `cargo build --release`
  did not get. On this machine that alone takes the original from
  0.823 s to 0.69 s. `release-lto` remains as a name for scripts.
* **Merkle leaves hashed on the GPU** ([GPU.md](GPU.md)). The four WHIR
  commitments of a flat proof hash 3.3 GB of standard BLAKE3 leaves, about
  1.4 CPU seconds on NEON. A Metal kernel hashes each finished block of
  codeword rows as the encode hands it over, from the same memory, with the
  parent levels following; the CPU keeps the NTT and the top of the tree.
  The GPU is used for direct leaf images of at least 65,536 leaves when the
  whole codeword is kept, in processes that asked for it: flat proofs and
  merge lists. One fresh merge keeps the CPU, because Metal's setup costs a
  fresh process some 40 ms of CPU that a 45 ms proof cannot recover.
* **Codewords and the witness stack in page-aligned buffers** (`pcs::Words`),
  so the GPU shares them without a copy. leanVM's opening chain takes that
  type; the change is in [gpu-merkle.patch](gpu-merkle.patch), which
  `setup.sh` applies last.
* **Round four of the BLAKE3 sumcheck pairs both 16-call halves** of a plane
  in one pass on ARM64, as the x86-64 build already did, sharing the weight
  load. About 4 ms of the 1,024-signature proof.
* **The first four sumcheck rounds on the Arm matrix unit** ([SME.md](SME.md)).
  The 260 weight sums per plane that rounds 0 to 3 need are one GF(2)
  bit-matrix product, and SME2's `BMOPA` does 16 key bits by 16 weight bits
  over one adder's 32 gates per instruction; the chip sustains about 8.2
  billion of them a second. The keys are derived word-sliced from the
  adders' operand words, so no bit-sliced circuit or 64 x 64 transposes run
  on this path, and the gate pairs the later rounds read come from a NEON
  transpose of the same words. Rounds 0 to 3 take about 97 ms instead of
  163; the two byte-histogram passes are gone. The kernel is detected at run
  time; `CROSSLINK_NO_SME` selects the histograms.
* **The sumcheck's gate storage is faulted in during the commitment**, on
  the rayon pool while the NTT runs on the other pool, instead of in the
  first sumcheck round.

### What did not pay, and why

* **The first four sumcheck rounds on the GPU, at sixteen threads.** 200 to
  250 ms against 160 ms on the CPU then (90 ms on the matrix unit now);
  splitting the planes between the two gave nothing at this thread count.
  [GPU.md](GPU.md) has the three forms measured and the arithmetic. With
  four threads or fewer the GPU's share pays, and is on by default there
  ("Fewer threads" below). This GPU sustains about
  0.7 T dependent 32-bit integer lane operations per second, 64-bit
  operations cost 2.5 times more, and 32 KB of threadgroup memory leaves one
  threadgroup per core once the 192-bit bucket tables are resident.
* **Profile-guided optimization** of the engine from two full proofs:
  −0.8% in eight interleaved pairs, three wins, noise.
* **`target-cpu=native` (apple-m4)** instead of the configured `apple-m1`:
  −0.09%, four of six pairs. The two targets differ in features the prover
  does not use.
* **Smaller NTT deep sub-blocks** (1 MiB to 4 MiB of codeword per task, to fit
  a core's share of L2): user time unchanged, system time up to three times
  higher from the extra page handling. The macOS budget of 16 MiB stands.
* **Excluding the efficiency cores** from either thread pool, or both: no
  change at 1,024 signatures.
* **Vectorizing the histogram bucket add** (two NEON loads, two XORs, two
  stores) and **skipping zero keys**: no change and a 30% slowdown
  respectively. The ARM64 kernels for rounds 0 to 3 already run at the
  microbenchmarked rate of the memory operations; the keys are random, so
  the skip's branch mispredicts.
* **Two 16-call groups per pass in round 2** to halve the reads of the packed
  gate pairs: no change, the bucket adds bound the round.
* **Shift-and-XOR reductions in the NTT butterfly** instead of the two
  `PMULL` folds: 2.5 cycles per butterfly against 1.5 to 1.8 for the
  present kernel in L1, on both one and twelve cores. Apple's carry-less
  multiplier issues about as fast as an XOR, as the kernel's author noted.
  The level-0 encode is 2.4 billion butterflies, so the kernel's rate puts
  its floor near 80 ms; the 134 ms measured is the rest memory traffic and
  the page faults of the fresh 1.9 GB codeword.
* **CPU hashing for the small extension codewords** (below 600 MB or 1 GB),
  to skip the GPU's per-buffer setup and the wait at the end of each level:
  within noise at 600 MB, 15 ms worse at 1 GB.
* **Pre-mapping the extension codewords for the GPU.** The four buffers
  made during the BLAKE3 sumcheck, faulted in on a thread and touched once
  by the GPU, then taken by the encodes. Level 1's wait for its leaves fell
  from 5.7 ms to under 1 ms and levels 3 and 4 lost a millisecond or two,
  but level 2's 10 to 12 ms wait did not move, so it is not the mapping;
  peak memory rose from 4.36 to 5.80 GiB, and the proof was 2.5% slower in
  six interleaved pairs (one win).
* **Fewer threads in the matrix-unit kernel.** A permit count on the
  kernel, the other threads waiting: 3 permits made round 0 130 ms, 4 made
  it 114 ms, 6 made it 99 ms and 8 matched the 90 ms of no limit. The
  machine has three units, and BLAKE3-Servil drives them from one thread
  while the rest hash on NEON. The restructuring that follows from it, the
  rayon workers preparing planes into a queue and a few threads running
  the kernel back to back, was 87 to 88 ms with 8 kernel threads, 96 with
  6, 114 with 4 and 155 with 2, and 100 to 105 with 10 to 16 (the threads
  then crowd the cores): one thread issues `BMOPA` at about a third of a
  unit's rate, so a unit needs three, and the pipeline's 3 ms gain did not
  pay for its channels and threads.
* **Buffers offset modulo 4 KiB** for the kernel's keys, tail and counts,
  which BLAKE3-Servil found the unit prefers: 88 to 92 ms either way.
* **The dense row build (round 7) and the NTT on the matrix unit.** Both are
  bit-matrix products too, but with a 128-deep reduction (the rows) or a
  64-deep one (a twiddle multiply), each 32-bit count feeds one output bit,
  so reading the tiles back costs more than the BitFold tables or the
  `PMULL` butterflies they would replace. Rounds 4 to 6 need field products
  per gate, which the unit does not do.

### Where the time goes now

Stage medians of the final build's fresh 1,024-signature proofs: witness
0.029 s, commitment 0.159 s, BLAKE3 sumcheck 0.281 s, wiring 0.010 s,
opening 0.119 s. Within the
BLAKE3 call sumcheck, rounds 0 to 3 are now the matrix unit's 75 ms floor
plus the CPU work beside it (about 97 ms), rounds 4 to 6 about 90 ms of
field products and bucket adds, and the dense row build of round 7 about
40 ms of BitFold table shuffles, each at the measured NEON rate. The NTT is
about 1.5 CPU seconds in the commit and 0.75 in the three deeper levels,
7.5 instructions per butterfly, and the level-0 encode alone 134 ms of
wall time. Page faults on the 4 GiB a fresh process touches cost about 0.7
CPU seconds of system time; a process that proves repeatedly keeps its
pages and runs about 8% faster.

### Memory tiers

The 4.4 GiB a fresh proof takes is three buffers alive together: the
whole level-0 codeword (1.9 GB, kept so the GPU hashes every leaf from it
and the opening reads its rows), the packed gate pairs of the sumcheck
(1.5 GB, read by rounds 4 to 6 and reused for the dense rows), and the
witness stack (0.9 GB). `--low-memory N` (or `CROSSLINK_LOW_MEMORY=N`)
trades time for two of them; every tier writes the same proof bytes.

| Tier | Peak RSS | Fresh prove | Fresh process | Warm prove | Fresh merge | What changes |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 0 ([flat](measurements/m4max/tier0-flat.csv), [merge](measurements/m4max/tier0-merge.csv)) | 4.36 GiB | 0.586 s | 0.630 s | 0.540 s | 44.6 ms | Everything stored and faulted in ahead. |
| 1 ([flat](measurements/m4max/tier1-flat.csv), [merge](measurements/m4max/tier1-merge.csv)) | 2.65 GiB | 0.763 s | 0.795 s | 0.769 s | 42.6 ms | No whole level-0 codeword: the encode runs half the cosets at a time into a half-size buffer, the CPU hashes the leaves as blocks finish, and the opening rebuilds the rows its queries need from the stack, 512 MiB of sub-blocks at a time. The gate pairs are allocated when the sumcheck starts, and freed pages go back to the kernel between stages and proofs. |
| 2 ([flat](measurements/m4max/tier2-flat.csv), [merge](measurements/m4max/tier2-merge.csv)) | 2.07 GiB | 1.294 s | 1.316 s | 1.288 s | 58.3 ms | The gate pairs are recomputed from the trace for each round that reads them (rounds 4 to 8), the dense rows start at 512 calls instead of 128 (0.3 GiB instead of 1.3), the extension levels keep no codeword either (their messages go lane-major through the same encode, an eighth of the cosets at a time, and their openings rebuild rows from the 50 MB message), and the rebuilds take 128 MiB at a time. |

Five harness passes per tier (ten fresh and ten warm flat proofs, twenty-five
merges); every proof of every tier is byte for byte the one tier 0 writes,
and the original build's verifier accepts them all. A warm process at tier
1 or 2 is no faster than a fresh one, because it returns its pages; its
peak is the fresh proof's too, 2.67 and 2.08 GiB for three proofs in a row, where
tier 0 reaches 4.50 GiB (the harness runs here were made before that last
release, so their warm peaks read 4.98 and 2.55 GiB).

`CROSSLINK_STAGE_RUSAGE=1` now prints the resident size after each stage,
which is how the peaks were placed. Tier 1's peak is the
sumcheck (stack plus gate pairs); tier 2's is the level-0 commit, the
stack plus one coset of the codeword (0.94 GB), which at rate 1/2 is the
smallest part the encode runs. Tier 0 is unchanged by the tiers: 0.561 s
against 0.569 s for the build before them in six interleaved pairs, three
wins each way. What did not help:
recomputing the gate pairs while keeping the dense rows at 128 calls
(the rows then need their own 1.3 GiB at round 7, and the peak does not
move), and the rebuild without a batch bound (every queried 16 MiB
sub-block materialised at once, 1.6 GiB).

The trade does not run far the other way. Tier 0 already stores every
intermediate, and a proof's time is arithmetic at the hardware's rates
(the NTT's carry-less products, the sumcheck's field products, the matrix
unit), not memory. What buys time with memory is keeping the process: see
the next section.

### Throughput

A proof is 6.6 CPU seconds of user time in a warm process, and keeps about
13 of the 16 cores busy on average over its stages (the commit 12, the
sumcheck 15, the opening 9). With the four efficiency cores worth about a
third of a performance core each, that is close to the machine's rate for
this work, so throughput follows the CPU seconds, and proving several
votes at once fills only the gaps. `flat prove-many --jobs K` runs K
proofs in flight on the process's shared pools, each with its own
storage (K times a tier's memory), and writes the same bytes:

| Six 1,024-signature proofs | Per proof | Proofs per second | CPU user seconds |
| --- | ---: | ---: | ---: |
| Fresh processes, one after the other | 0.630 s | 1.59 | 7.8 each |
| One process, `prove-many` | 0.532 s | 1.88 | 39.7 |
| One process, `--jobs 2` | 0.517 s | 1.93 | 40.2 |
| One process, `--jobs 3` | 0.526 s | 1.90 | 40.9 |
| Two processes at once, 12 threads each | 0.515 s | 1.94 | |
| Four processes at once, 4 threads each | 0.511 s | 1.96 | |

The warm process is the larger gain: its pages and GPU mappings stay, and
it skips the 0.7 s of page faults a fresh proof pays. Concurrency adds a
few percent by filling the opening's idle cores and the GPU's and matrix
unit's idle time, and more jobs than two cost contention. Two things did
not help: a permit count that lets only 8, 6 or 4 threads issue to the
matrix unit at once, the rest sleeping (CPU rose from 40.7 to 43.6 user
seconds and throughput fell, so a thread issuing `BMOPA` holds its core
for the kernel's whole duration whatever the queue), and the byte
histograms in place of the unit (8.2 CPU seconds a proof against 6.6).
Lower CPU seconds come from the same places as lower latency: the NTT at
the `PMULL` rate, the field products of rounds 4 to 6, and round 7's
tables.

**Recommendation: one long-lived process, proving sequentially.** That is
where the gain is (0.532 s against 0.630 s a proof), it keeps the latency
of each vote at its lowest, and it needs one tier's memory. `--jobs 2`
adds 3% of throughput for double the memory and about double the latency
of each proof, so it suits only a host with bursts of independent proofs
and nobody waiting on one; a finalizer proving its own vote once a height
is not that.

### Fewer threads

The proof scales nearly linearly to eight threads and gains a fifth more
from the last eight (the efficiency cores and the pools' overhead):

| Threads (`RAYON_NUM_THREADS`, `CROSSLINK_POOL_THREADS`) | Prove | Commit | Sumcheck | Opening | CPU user |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 5.06 s | 1.27 s | 2.59 s | 0.85 s | 4.9 s |
| 2 | 2.61 s | 0.65 s | 1.32 s | 0.46 s | 5.0 s |
| 4 | 1.42 s | 0.35 s | 0.72 s | 0.25 s | 5.2 s |
| 8 | 0.80 s | 0.20 s | 0.39 s | 0.16 s | 5.6 s |
| 16 | 0.66 s | 0.18 s | 0.29 s | 0.14 s | 6.7 s |

With one thread the GPU and the matrix unit matter more, since they are
engines the thread hands work to: without the GPU the proof takes 6.5 s,
without SME 6.2 s. The GPU share of the first sumcheck rounds
([GPU.md](GPU.md)), which loses at sixteen threads, wins here: round 0 from
one thread takes 764 ms on the matrix unit (one issuing thread reaches a
third of a unit's rate and prepares the planes alone) and 275 ms with the
GPU taking 0.7 of the planes, the proof 5.16 s against 4.76 s. At two
threads the share saves 150 ms of round 0 and 3% of the proof, at four
54 ms and 3%, and from eight threads nothing, so the default share is 0.7
up to two threads, 0.5 at four and none above; `CROSSLINK_GPU_PLANES`
overrides it. Every proof of that sweep was compared with the reference,
which is how the kernel's missing tail sums were found (GPU.md).

**The NTT on the GPU** ([GPU.md](GPU.md)) takes the next 1.2 s off one
thread: the base encode falls from 1,755 ms to 160 ms and the extension
encodes from 0.6 s to 0.13 s, the proof from 4.70 s to 3.47 s, with every
proof byte for byte the reference. At two threads 2.51 s becomes 1.98 s,
at four 1.42 s becomes 1.29 s; at eight it is a tie and at sixteen a loss
of a tenth, since the CPU's encode streams into the hasher as it goes, so
the GPU encode is on by default up to four threads (`CROSSLINK_GPU_NTT`
overrides).

**Round 7's dense rows and the message's transpose on the GPU**
(GPU.md) take another 0.55 s off: round 7 falls from 642 ms to 203 ms
and the commit from 0.36 s to 0.23 s, byte for byte the reference. Both
run only where their buffers are shared with the GPU, which the sumcheck
share decides (up to four threads), and `CROSSLINK_GPU_DENSE` overrides
the rows. With all of it, on an idle machine:

| Threads | CPU paths only | GPU share, encode, rows and transpose |
| ---: | ---: | ---: |
| 1 | 5.06 s | 2.72 s |
| 2 | 2.61 s | 1.66 s |
| 4 | 1.42 s | 1.11 s |
| 8 | 0.80 s | 0.78 s |
| 16 | 0.66 s | 0.59 s |

(At eight threads only the sumcheck share's gate is off; at sixteen all
of them are, and the row is the same build.) A single-threaded proof is
now 2.7 s: witness 0.25 s, commit 0.23 s, the BLAKE3 call sumcheck 1.8 s
(round 0 0.28 s, rounds 4 to 6 1.2 s of field products per gate, round 7
0.20 s, the rest 0.15 s), links 0.1 s, opening 0.39 s. Rounds 4 to 6 are now 43% of it, and they resist the GPU: each
gate's two 192-bit products need a carry-less multiply the GPU lacks, at
some 2,000 lane operations a product, which would only match one thread.
A reformulation that pays is the matrix unit's: the round's sum over
gates of w · X · Y, with X and Y subset sums of eq over the gate's bits,
is a sum over pairs of calls (c, d) of eq_c eq_d times the weight sums
keyed by the AND of bit c of x and bit d of y, which are bit-matrix
products like rounds 0 to 3's with 256 to 4,096 keys a gate instead of
260; the BMOPA work is about 2 G operations for the three rounds, a
quarter of a second of the unit. But one thread drives the unit at a
third of its rate (round 0 above), so from one thread that is some 2.5 s,
worse than the 1.2 s now, and with sixteen threads it is more than the
85 ms the three rounds take on the CPU; so it is not built. Page faults
are 0.7 s of a fresh single-threaded proof, so the long-lived process
matters most here.

### Reproduce

```sh
./setup.sh
cargo build --release --locked --bin crosslink-engine
(cd ../statement && cargo build --release --locked --example fixture)
out=$(mktemp -d)
python3 bench-full.py --signatures 1024 --passes 5 "$out/results"
echo "$out/results"
```

`CROSSLINK_NO_GPU=1` selects the CPU builder and `CROSSLINK_NO_SME=1` the
byte histograms in the same binary, `--low-memory 1` or `2` the memory
tiers above, `--jobs K` several proofs in flight in `prove-many`; `CROSSLINK_STAGE_RUSAGE=1`,
`CROSSLINK_SPANS=1` (`2` for every span in order) and `CROSSLINK_GPU_TRACE=1`
print the stage, span and GPU timings used above. The raw CSV files of the
two harness runs are in [measurements/m4max/](measurements/m4max/).

## Earlier builds on virtual Macs and a Raspberry Pi

**Historical results.** See the [BLAKE3-only engine](BLAKE3.md) for the
v3 rollout and the section above for the physical M4 Max. The timing and
proof-format details below refer to earlier builds.

See the [paired ARM64 runs](ARM64-PAIRED.md) for the comparison of
`ed24bb3f` and `26086f97` on a physical Raspberry Pi 5 and on one virtual
M1. The measurements below cover the initial Apple CPU and NEON changes.

## 1,024 BLINCS-128 signatures and 2-to-1 recursion

Neither virtual M1 met the five-second target. Across the two machines
the fastest fresh flat proof took **5.236 s** to prove and **5.266 s**
through process exit. The fastest warm proof took **5.049 s** to prove.
All ten fresh x64 control runs finished within five seconds, including I/O.

Both GitHub runners reported an Apple M1 (Virtual), 3 vCPUs, 7 GiB and
macOS 15.8.3. The control used 16 vCPUs on the i7-13700HX Linux laptop
VM. Each row gives medians of ten fresh and ten warm samples on one
machine. Wall and separate verification refer to fresh runs. Memory is
maximum RSS, given for fresh and resident processes respectively.

| Machine | Flat prove | Fresh wall | Warm prove | Separate verify | Peak GiB, fresh / resident |
|---|---:|---:|---:|---:|---:|
| [M1 job 1](measurements/arm64/full-mac1-flat.csv) | 15.571 s | 15.658 s | 13.040 s | 24.00 ms | 4.19 / 4.30 |
| [M1 job 2](measurements/arm64/full-mac2-flat.csv) | 7.707 s | 7.746 s | 5.473 s | 13.04 ms | 4.19 / 4.30 |
| [x64 control](measurements/arm64/full-x64-flat.csv) | 2.301 s | 2.348 s | 2.069 s | 14.68 ms | 4.32 / 4.44 |

| Machine | Merge prove | Fresh wall | Warm prove | Separate verify | Peak MiB, fresh / resident |
|---|---:|---:|---:|---:|---:|
| [M1 job 1](measurements/arm64/full-mac1-merge.csv) | 814 ms | 958 ms | 686 ms | 39.37 ms | 547 / 583 |
| [M1 job 2](measurements/arm64/full-mac2-merge.csv) | 586 ms | 669 ms | 585 ms | 26.74 ms | 543 / 579 |
| [x64 control](measurements/arm64/full-x64-merge.csv) | 346 ms | 430 ms | 301 ms | 20.35 ms | 734 / 749 |

The two flat proofs were 446,032 and 445,744 bytes. The recursive
certificate was 520,922 bytes in height order and 521,818 bytes in
reverse order. Every output verified in a separate process. The
[inputs and proofs](measurements/arm64/full.sha256) matched across
architectures. The x64 verifier independently accepted the downloaded
certificates and rejected substituted heights and reversed statements.
The original signed batches passed native signature verification on x64.

### Why the individual runs matter

Fresh proving times ranged from 8.54 to 27.82 s on job 1 and 5.24 to
12.16 s on job 2. The hash stage varied most. Each runner had five
fresh runs with fewer than 500,000 page reclaims and five with more.
Median hash time in the two groups was 4.37 vs 12.79 s on job 1 and
2.57 vs 6.94 s on job 2. This split was observed after the runs.
[Job 1](measurements/arm64/full-mac1-host.txt) reported system swap
usage rising from zero to 110.69 MiB. [Job 2](measurements/arm64/full-mac2-host.txt)
reported zero at both snapshots. These observations suggest measuring
memory pressure alongside CPU time on physical hardware. They do not
identify a cause or predict dedicated M4 performance.

### Method and reproduction

The [two macOS jobs](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50545818479)
used the prover from `daf60c1e` and the same WHIR profile 1 as the
[Linux reference](../BENCHMARKS.md). Each job generated two votes with
deterministic public test keys. The same 1,024 validators signed each
vote at heights 10 and 11. Each flat proof covers 574,464 BLAKE3 calls.
Signing, compilation, and a separate verification process are excluded
from proving and prover wall times.

Each runner measured five fresh flat processes per height and ten
fresh merges in order 10 then 11. Each merge starts with two complete
proofs already available. It covers 2,048 signatures on two votes.
For each workload, five more processes ran three jobs apiece. Warm
measurements use jobs 2 and 3, ten samples per runner. Consecutive
jobs alternate heights or reverse the order of the two votes. The
first job in each group is recorded separately. Each job starts
a new transcript and produces a new proof.

[Raw CSV files](measurements/arm64/) use the prefix `full-`.
`process_us` measures the prover process through exit, including I/O
and the self-check. `peak_kib` is maximum resident memory. Both fields
cover the entire process and repeat across rows for jobs in the same
process. The warm proving timer is per job. `separate_verify_ms` is
the verification timer in a fresh process, after any setup.
`verify_process_us` includes startup, input reads, setup and exit.
The macOS runner reports peak RSS via BSD time. The Linux control
runs under an 8 GiB virtual address limit.

Run from this directory with Python 3.9 or later and system time
(GNU time on Linux). The destination must be a new directory.
Use `--signatures 8 --passes 1` for a quick test.

```sh
./setup.sh
cargo build --release --locked --bin crosslink-engine
(cd ../statement && cargo build --release --locked --example fixture)
out=$(mktemp -d)
python3 bench-full.py --signatures 1024 --passes 5 "$out/results"
echo "$out/results"
```

## Small-batch CPU and NEON comparison

On GitHub's virtual M1 (macOS 15, 3 vCPUs, 7 GiB, Rust 1.100.1),
the Apple build won all 12 matched pairs for each workload.
The [final comparison](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50544015217)
uses the original engine at `605beb67` and the same code with the Apple
target and NEON changes. These are medians from fresh processes.
Speedup divides the two proving medians. Wall includes process startup,
setup and the built-in check. RSS is the largest measured for the new build.

| Workload | Original prove ms | New prove ms | Speedup | New wall ms | Verify ms | Proof bytes | Peak MiB¹ |
|---|---:|---:|---:|---:|---:|---:|---:|
| 8 signatures | 448.80 | 90.50 | 4.96× | 101.07 | 3.92 | 227,880 | 52 |
| 16 signatures | 841.95 | 180.25 | 4.67× | 201.48 | 7.08 | 229,872 | 90 |
| 32 signatures | 1,332.65 | 276.50 | 4.82× | 300.82 | 8.02 | 244,328 | 149 |
| 64 signatures | 2,872.90 | 722.50 | 3.98× | 743.88 | 15.24 | 260,496 | 281 |
| Merge 2 × 8 | 5,904.76 | 753.71 | 7.83× | 817.56 | 10.64 | 303,898 | 540 |

¹ Rounded down to whole MiB. Merge timing excludes child generation.
The hosted machine varied substantially between runs. Compare binaries
within a run. These small tests isolate the CPU and kernel changes.

The main gain came from CPU selection. macOS reported PMULL, AES and SHA3
support even though automatic compiler detection omitted them. With
the Apple target held fixed, the transpose improved the median 16-byte
BitFold kernel from 651 to 488 ns per 64 rows. Warm 64-signature proofs
took 459.30 versus 463.45 ms, with a median paired change of +0.2%.
Merge medians were 633.29 versus 627.60 ms. The kernel improvement
does not establish an end-to-end speedup by itself.

### Raw measurements

The [CSV files](measurements/arm64/) use `mac` for the virtual M1,
`arm` for Linux ARM64 and `x64` for the Linux Intel control.

* [fold](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50542926804)
  compares the original engine with enabling BitFold in the ARM64 BLAKE3
  curvature calculation. Suffixes 1 and 3 give jobs per process.
  The Linux ARM64 fresh 64-signature median rose from 359.7 to 385.5 ms.
  The x64 control kept the same algorithm.
* [variants](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50543312777)
  compares the original engine with the transpose alone (zip), the
  transpose plus the curvature change (fold), and the transpose plus
  32-byte histogram entries (aligned). Neither additional change showed
  a consistent advantage. Both were dropped.
* [transpose](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50543806314)
  isolates the NEON change under automatic CPU detection.
* [apple](https://github.com/ShieldedLabs/crosslink_monolith/actions/runs/50544015217)
  uses the original versus both changes for fresh and parent. For zip
  and zipparent both builds use the Apple target. Micro files measure
  prepared kernels, with a scalar agreement check before timing.

### What changed

The virtual M1 exposed only `neon` to `rustc -C target-cpu=native --print cfg`.
leanVM selects hardware polynomial multiplication (PMULL) at compile time
using Rust's `aes` feature. The engine now selects `apple-m1` on
`aarch64-apple-darwin`. This matches the target features of the default
Apple Silicon Rust target on the tested toolchain and also enables SHA3
instructions. The CPU comparison changes all those features together.
A physical Mac that already detects them may see much less benefit.
Other targets keep `native`. Cargo environment overrides such as
`RUSTFLAGS` still take precedence. Run Cargo from the engine directory.

The [NEON patch](arm-bitfold.patch) transposes byte planes into 64-bit
limbs with vector ZIP instructions. It changes the existing ARM64
implementation of leanVM's BitFold. It preserves the BLAKE3 circuit,
field, proof format and WHIR settings. The local x64 release binaries
before and after the patch had identical `.text` sections.

### Measurement method

Each flat fixture contains real BLINCS-128 signatures from deterministic
public test keys. The recursive test merges two eight-signature proofs
at heights 10 and 11. Inputs are generated before timing. Profile 1 is
used throughout. Each pair alternates which executable starts first.
Fresh measurements launch a new process each time. In three-job runs,
jobs 2 and 3 share a process and are correlated. Process wall time and
RSS in those rows cover the entire group. The prover measures verification
internally for flat proofs. The merge harness also calls the verifier in
a separate process. The harnesses require identical proof bytes.
Linux applies an 8 GiB virtual address limit. macOS reports peak RSS via
`/usr/bin/time -l` and runs without that address limit.

Local QEMU tests cross-checked Linux ARM64 and x64 for 8, 16, 32 and
64 signatures. For each of the four WHIR profiles, both eight-signature
children and the recursive parent matched byte for byte. Both builds
verified each other's parents. QEMU was used only to check correctness.
The 1,024-signature regression check verifies a stored proof.

### Run a local comparison

From this directory on Apple Silicon, use the following to isolate CPU
selection with the same NEON implementation in both binaries. Omit any
existing Rust flag overrides. The fixture keys are public.

```sh
./setup.sh
out=$(mktemp -d)
RUSTFLAGS="-C target-cpu=native" cargo build --release --locked --bin crosslink-engine
cp target/release/crosslink-engine "$out/native"
cargo build --release --locked --bin crosslink-engine --example bench_bitfold
cp target/release/crosslink-engine "$out/apple"
target/release/examples/bench_bitfold
(cd ../statement && cargo build --release --locked --example fixture)
fixture=../statement/target/release/examples/fixture
"$fixture" 64 "$out/64.batch" "$out/64.public" 10
python3 bench-sumcheck.py --passes 12 --resources --reference "$out/native" \
  --engine "$out/apple" "$out/64.batch" > "$out/flat.csv"
for h in 10 11; do
  "$fixture" 8 "$out/$h.batch" "$out/$h.public" "$h"
  "$out/apple" flat prove "$out/$h.batch" "$out/$h.proof"
  "$out/native" flat verify "$out/$h.public" "$out/$h.proof"
done
python3 bench-merge-pairs.py --passes 12 --reference "$out/native" \
  --engine "$out/apple" "$out/10.public" "$out/10.proof" \
  "$out/11.public" "$out/11.proof" > "$out/merge.csv"
echo "$out"
```
