# GPU Merkle hashing on Apple Silicon

## Merkle leaves

* The [metal crate](metal/src/lib.rs) carries one hashing kernel, built
  into a Metal library by `build.rs`: a keyed single-chunk BLAKE3 of whole
  64-byte blocks per thread, with `CHUNK_END | ROOT` on the last block. The same
  kernel hashes 448- or 384-byte leaves and 64-byte parent nodes. A test
  compares every digest with the `blake3` crate on three leaf shapes.
* [The Merkle prover](upstream/crates/prover/pcs/src/merkle.rs) keeps each codeword in a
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
  use it.

## Reproduce

```sh
cargo build --locked --profile release-lto --example compact_v5
bin=target/release-lto/examples/compact_v5
"$bin" fixture 1024 0 10 /tmp/h10.batch
CROSSLINK_GPU_TRACE=1 "$bin" prove /tmp/h10.batch /tmp/h10.public /tmp/gpu.proof
CROSSLINK_NO_GPU=1 "$bin" prove /tmp/h10.batch /tmp/h10.public /tmp/cpu.proof
cmp /tmp/gpu.proof /tmp/cpu.proof
(cd metal && cargo test --release)
```

`CROSSLINK_GPU_TRACE=1` prints the wait for the last leaf dispatch and the
time of the parent levels for each commitment. `CROSSLINK_STAGE_RUSAGE=1`
prints wall, user and system time per proving stage, and
`CROSSLINK_SPANS=1` the time inside each prover tracing span.

## Additive NTT

The [Metal NTT](metal/src/ntt.metal) runs one to three layers per pass
on the retained codeword buffer. Each thread owns a group of two, four,
or eight rows. Each threadgroup builds tables of twiddle products and
uses lookups and XORs for the butterflies. The first inverse-rate layers
replicate block zero. The host can also use Metal to transpose the
message into block zero when the witness buffer is registered.

The prover selects GPU encoding for full retained codewords with at
most four worker threads by default. Set `CROSSLINK_GPU_NTT=1` or `0`
to override the thread-count policy. On failure, the host retries from
the immutable message. The Metal crate tests the GPU codeword against
the scalar transform.

## BLAKE3 sumcheck

The [sumcheck kernels](metal/src/sumcheck.metal) transpose each plane,
compute the gate pairs and collect the sums used in the first four
rounds. The dense-row kernel uses the transposed planes to construct the
rows that later CPU rounds fold. `CROSSLINK_GPU_PLANES` controls the plane
share and `CROSSLINK_GPU_DENSE` overrides dense-row selection.
`CROSSLINK_GPU_CHECK=1` compares the accelerated planes with a CPU pass.
