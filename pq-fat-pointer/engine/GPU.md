# GPU Merkle hashing on Apple Silicon

The prover hashes 3.3 GB of standard keyed BLAKE3 per 1,024-signature
proof: every row of the level-0 codeword (1.88 GB) and of the three
deeper WHIR codewords (805, 403 and 201 MB) becomes a Merkle leaf, and
the parents above them. On NEON that costs about 1.4 CPU seconds at
2.5 GB/s per core. The Apple GPU hashes the same leaves in a few
milliseconds per gigabyte from the same unified memory. The digests are
standard BLAKE3, so the proof bytes do not change. All measurements
below are on a MacBook Pro with an Apple M4 Max (12 performance and 4
efficiency cores, 40 GPU cores, 128 GiB), macOS 27.0, Rust 1.100.1.

## What changed

* The [metal crate](metal/src/lib.rs) carries one hashing kernel, built
  into a Metal library by `build.rs`: a keyed single-chunk BLAKE3 of whole
  64-byte blocks per thread, with `CHUNK_END | ROOT` on the last block. The same
  kernel hashes 448- or 384-byte leaves and 64-byte parent nodes. A test
  compares every digest with the `blake3` crate on three leaf shapes.
* [gpu-merkle.patch](gpu-merkle.patch) keeps each codeword in a
  page-aligned buffer (`Words`) that is registered with the GPU as a
  shared `MTLBuffer` without a copy. The encode hands each finished block
  of rows to the tree builder as before; the GPU builder dispatches the
  leaf hashing of that block asynchronously, so hashing overlaps the
  transform. Blocks handed over from a pass's scratch rather than the
  codeword are hashed from the kept codeword at the end instead. The GPU
  then climbs the tree to about a thousand nodes, and the CPU hashes the
  top levels. The result is the same `CutTree` the CPU builder produces.
* The GPU is used only for direct leaf images of whole blocks with at
  least 65,536 leaves, when the whole codeword is kept. Everything else,
  every other operating system, and any process with `CROSSLINK_NO_GPU`
  set keep the CPU path. `crosslink_metal::warm()` runs the Metal setup
  on a background thread during input parsing, in the processes that will
  use it (see below).

Two first attempts did not pay. Wrapping the finished codeword after the
encode and hashing it in one dispatch cost 20 to 40 ms: the driver maps a
fresh 1.9 GB buffer into the GPU page tables on first use. Mapping the
pages ahead with a read-touch kernel while the CPU wrote them made it
worse, because pages the GPU first saw before the CPU wrote them were
remapped on write. Dispatching each block right after the CPU wrote it
avoids both: the mapping cost rides inside the transform, and the hash of
the last block completes within a millisecond of the encode.

## Measurements

Interleaved fresh processes on the same `release-lto` binary, 1,024
signatures, height 10, GPU on against `CROSSLINK_NO_GPU=1`. Five passes
each, alternating order. Every proof was byte-identical to the reference
certificate and verified by a separately built verifier.

| Path | Prove median | Process wall median | Commit | Open | Peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: |
| CPU hashing | 0.7065 s | 0.756 s | 0.191 s | 0.138 s | 4.34 GiB |
| GPU hashing | 0.6392 s | 0.679 s | 0.155 s | 0.117 s | 4.36 GiB |

The GPU build won all five pairs. Inside the commit stage the GPU finishes
the 4.2M leaves within 0.2 ms of the NTT and the twelve parent levels in
about 5 ms. The commit's remaining time is the NTT itself, about 1.5 CPU
seconds over 12 busy threads. [ARM64.md](ARM64.md) has the full harness
results against the original branch.

Metal's setup, the device and the compiled pipelines, costs a fresh process
about 40 ms of CPU. `crosslink_metal::warm` starts it on a background thread,
and `ready` waits for it only in a process that called `warm`: the CLI does
so for flat proofs, where the witness build covers the wait, and for merge
lists, which amortize it; one fresh merge takes about 45 ms on the CPU and
keeps the CPU. The shaders are compiled into a library by `build.rs` when
the Metal toolchain is present, so no process compiles them from source.

## Reproduce

```sh
./setup.sh
cargo build --locked --profile release-lto --bin crosslink-engine
(cd ../statement && cargo build --release --locked --example fixture)
../statement/target/release/examples/fixture 1024 /tmp/h10.batch /tmp/h10.public 10
CROSSLINK_GPU_TRACE=1 target/release-lto/crosslink-engine flat prove /tmp/h10.batch /tmp/gpu.proof
CROSSLINK_NO_GPU=1 target/release-lto/crosslink-engine flat prove /tmp/h10.batch /tmp/cpu.proof
cmp /tmp/gpu.proof /tmp/cpu.proof
(cd metal && cargo test --release)
```

`CROSSLINK_GPU_TRACE=1` prints the wait for the last leaf dispatch and the
time of the parent levels for each commitment. `CROSSLINK_STAGE_RUSAGE=1`
prints wall, user and system time per proving stage, and
`CROSSLINK_SPANS=1` the time inside each leanVM tracing span.

## The NTT on the GPU: pays with four threads or fewer

The additive NTT's layers run on the GPU when the codeword is kept whole
and the pool has at most four threads, or when `CROSSLINK_GPU_NTT=1` asks
(`=0` forbids). `ntt.metal` runs one to three layers per pass in place on
the GPU-registered codeword buffer: each thread owns a row group of two,
four or eight rows and runs its butterflies breadth-first, as the CPU's
radix-8 kernel does. The GPU has no carry-less multiply, but a twiddle is
the same for every butterfly of its block, so each threadgroup builds
sixteen 16-entry tables of `t * (nibble << 4k)` per twiddle in threadgroup
memory (14 KiB for the seven twiddles of three layers) and a product is
sixteen lookups and XORs. The twiddles come from the eval table's rows,
subset sums over the block index's bits. The first `log_inv_rate` layers
are replicas of block 0, a blit copy. The CPU writes block 0 (the
transposed lane-major message, or a copy of the row-major one), and if the
GPU declines after all, the in-place CPU transform finishes from it.

Measured on the M4 Max at 1,024 signatures, proofs byte for byte the
reference at every setting:

| Encode | One CPU thread | GPU |
| --- | ---: | ---: |
| Base, 2^22 rows of 56 words, 21 layers | 1,755 ms | 160 ms |
| Extension, 2^21 rows of 48 words, 17 layers | 393 ms | 75 ms |
| Extension, 2^20 rows of 48 words | 143 ms | 30 ms |

| Threads | Proof, CPU encode | Proof, GPU encode |
| ---: | ---: | ---: |
| 1 | 4.70 s | 3.47 s |
| 2 | 2.51 s | 1.98 s |
| 4 | 1.42 s | 1.29 s |
| 8 | 0.95 s | 0.98 s |
| 16 | 0.80 s | 0.88 s |

From eight threads the CPU's encode, which streams every finished block
into the hasher as it goes, is as fast or faster, so the default gate is
four threads. The test `gpu_encode_matches_the_scalar_transform` in the
Metal crate compares the GPU's codeword with a scalar statement of the
transform (`ntt::reference`, the field, the eval table and the layer
sweeps written out) at six shapes, including odd lane counts, partial
threadgroups and a rate of a quarter; `cargo run --release --example
ntt_bench -- 22 56` times the base encode alone (120 ms with the buffer
already resident).

The message's transpose into block 0 also runs on the GPU when the
message is registered (the shared witness stack, so at the same thread
counts as the sumcheck share): `ntt_transpose` turns 32 rows per
threadgroup through a tile, 58 ms for the 54 lanes of 2^21 words against
about 150 ms on one CPU thread. The commit of a single-threaded proof is
0.23 s with both.

## Round 7's dense rows on the GPU: pays with four threads or fewer

Round 7 of the BLAKE3 call sumcheck builds one dense row of 11,905
192-bit words per 128 calls: coordinate c is the sum of the eq weights of
the row's calls with bit c set, sixteen byte-table lookups per coordinate
on the CPU (BitFold). `dense_rows` in `sumcheck.metal` does the same from
the `transpose` kernel's bit-sliced planes, one thread per coordinate,
and writes the rows into the shared gate storage, where the CPU's later
rounds fold them. It runs when that storage is shared with the GPU and
the pool has at most four threads (`CROSSLINK_GPU_DENSE=1` or `=0`
overrides): 84 ms for the 4,488 rows of 1,024 signatures, where one CPU
thread took 440 ms of round 7's 642 ms; the round is 203 ms with it, the
rest being the fold of the rows that follows. The test
`gpu_planes_match_the_cpu_planes` compares every word of every row with
the CPU builder's, including the partial last row.

## The first sumcheck rounds on the GPU: pays only with few threads

The BLAKE3 call sumcheck's first four rounds take about 160 ms of the
proof on the CPU: byte histograms of 192-bit gate weights keyed by bits of
the Boolean gate inputs, about 30 bucket adds per gate per plane of 64
calls. `sumcheck.metal` ports them: a `transpose` kernel bit-slices each
plane of the committed trace, and a `histograms` kernel runs the bit-sliced
BLAKE3 circuit with one SIMD group per G function column, rotations as
lane shuffles and the diagonal passes exchanged through threadgroup
memory, then forms the same 260 sums the x86-64 GFNI path uses, so the
CPU finishes rounds 0 to 3 from them unchanged. The result is byte for
byte the reference proof: the test `gpu_planes_match_the_cpu_planes` in
`native-blake3` compares the kernel's 260 raw sums, the unpacked tables and
the gate pairs of every plane with the CPU's, and `CROSSLINK_GPU_CHECK=1`
makes a proof compare every plane it assembled with a CPU-only pass.
By default the GPU takes a share of the planes only when the thread pool
is small (below); `CROSSLINK_GPU_PLANES` sets any share.

At the full thread count it is slower. Three forms were measured on
the M4 Max at 1,024 signatures (8,976 planes):

* Threadgroup-memory histograms, four 256-bucket tables of 24 bytes per
  pass with `atomic_fetch_xor`, need eight passes over the bit-sliced trace.
  The tables leave one threadgroup per GPU core, so each pass is
  latency-bound at 18 to 22 ms (atomics about 6 ms of that): 220 to 250 ms
  in all, after prefetching each G function's carries and skipping zero
  keys. A standalone kernel with 256 free-running threads per table set
  reaches 64 G bucket adds per second, but the circuit's dependent chain
  cannot use that rate at that occupancy.
* Table-free sums with `simd_ballot` lane masks and popcount parities,
  one pass, 4 KB of threadgroup memory: about 200 ms. Every formulation of
  the accumulation costs 300 to 500 lane operations per gate, and this GPU
  sustains about 0.7 T dependent 32-bit integer lane operations per second
  (64-bit operations cost 2.5 times more; ballots, shuffles, `popcount` and
  `simd_xor` each about one operation).
* Splitting the planes between the GPU and the CPU at shares of 0.3 to 0.5
  did not shorten the rounds: the GPU's share ran slower per plane beside
  the busy CPU, and the bit-slice transpose's first-touch cost does not
  shrink with the share.

With fewer CPU threads the GPU is a second engine, and its share pays.
Round 0 and the whole proof at 1,024 signatures, every proof byte for byte
the reference (`RAYON_NUM_THREADS` and `CROSSLINK_POOL_THREADS` set
together):

| Threads | Share 0 | Best share | Round 0 | Proof |
| ---: | ---: | ---: | ---: | ---: |
| 1 | 764 ms, 5.16 s | 0.7 | 275 ms | 4.76 s |
| 2 | 373 ms, 2.59 s | 0.7 | 221 ms | 2.51 s |
| 4 | 221 ms, 1.42 s | 0.5 | 167 ms | 1.38 s |
| 8 | 130 ms, 0.80 s | none (0.3: 126 ms, 0.80 s) | | |
| 16 | 91 ms, 0.62 s | none (0.2: 110 ms, 0.65 s) | | |

The default share is therefore 0.7 up to two threads, 0.5 at three or
four, and none above (`plane_share` in `metal/src/sumcheck.rs`).

Until 21 December 2026 this path produced invalid proofs. The kernel's
word count `KEY_BITS / 32` was 8 in integer division, not the 9 its
comment claimed, so the tail's four sums were never accumulated and came
back zero. The 256 key-word sums were right, so rounds 0 to 2 matched the
CPU and round 3 diverged, where the tail enters the mixed products, and the
engine's own verification rejected every such proof. The earlier statement
here that the proofs were byte for byte the reference was wrong: the
timings had been read from runs that failed after their stage times
printed. The test above now covers the raw sums, and every number in the
table came from a proof compared with the reference.

The committed trace lives in a page-aligned, GPU-registered buffer for
this path, which also keeps the stack type (`pcs::Words`) uniform.
