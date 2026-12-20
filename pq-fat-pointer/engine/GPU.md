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

* The [metal-hash crate](metal-hash/src/lib.rs) compiles one Metal
  kernel at first use: a keyed single-chunk BLAKE3 of whole 64-byte
  blocks per thread, with `CHUNK_END | ROOT` on the last block. The same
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
  set keep the CPU path. `metal_hash::warm()` runs the Metal setup on a
  background thread during input parsing; the first process after a
  rebuild pays about 40 ms to compile the shader, which macOS then caches.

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
seconds over 12 busy threads.

## Reproduce

```sh
./setup.sh
cargo build --locked --profile release-lto --bin crosslink-engine
(cd ../statement && cargo build --release --locked --example fixture)
../statement/target/release/examples/fixture 1024 /tmp/h10.batch /tmp/h10.public 10
CROSSLINK_GPU_TRACE=1 target/release-lto/crosslink-engine flat prove /tmp/h10.batch /tmp/gpu.proof
CROSSLINK_NO_GPU=1 target/release-lto/crosslink-engine flat prove /tmp/h10.batch /tmp/cpu.proof
cmp /tmp/gpu.proof /tmp/cpu.proof
(cd metal-hash && cargo test --release)
```

`CROSSLINK_GPU_TRACE=1` prints the wait for the last leaf dispatch and the
time of the parent levels for each commitment. `CROSSLINK_STAGE_RUSAGE=1`
prints wall, user and system time per proving stage, and
`CROSSLINK_SPANS=1` the time inside each leanVM tracing span.
