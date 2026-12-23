# Native BLAKE3 proving

Use [flat](FLAT.md) for up to 1,024 signatures on a single vote. Use
[merge](MERGE.md) to combine two to eight complete flat proofs. These
are the two default commands. Both use standard BLAKE3 for the proof
transcript, statement binding, grinding and Merkle authentication.
The new format requires re-proving old certificates. The BLINCS-128
signature scheme and signed vote remain unchanged.

See the [paired full-size measurements](PROVING.md), the [v3 protocol](BLAKE3.md), the [formal scope](../formal/SECURITY.md) for assumptions and
the [replay instructions](../formal/README.md) for the Lean/Rust checks.

```sh
./setup.sh
cargo build --locked --profile release-lto --bin crosslink-engine
target/release-lto/crosslink-engine flat verify ../lean/tests/vectors/packed-1024.public tests/vectors/flat-1024.proof
```

## Host field arithmetic

The default `host-products` feature uses PCLMULQDQ on x86-64 or PMULL
on AArch64 when enabled by the compilation target. Both compute the
same carry-less product used to verify WHIR and to check the children
of a merge. The verifier keeps its original field reduction and its
ban on unsafe code. The [two intrinsics](host-clmul/src/lib.rs) live
in a separate dependency. Other targets use the portable verifier.
Build with `--no-default-features` to select the portable verifier on
the same CPU. This switch leaves the prover's SIMD settings unchanged.

```sh
cargo test --locked --release --test host_products
cargo test --locked --release --no-default-features --test host_products
```

## Reproduce

Run in this directory. The setup script fetches the exact
[leanVM revision](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16)
into the ignored `upstream/` directory. It applies the [execution patch](leanvm.patch),
[verifier exports](flat.patch), [recursive transcript access](recursion.patch),
[WHIR scheduling changes](whir.patch), [parallel codeword initialization](whir-prefault.patch),
[reuse of lane evaluations](whir-lanes.patch), [parallel first writes to the VM buffers](vm-pages.patch),
the [ARM64 NEON transpose](arm-bitfold.patch), [ARM64 encoding changes](arm-whir.patch),
[AVX2 encoding tiles](x86-whir.patch)
and [NEON rotations on CPUs without SHA3](arm-keccak.patch).
The [BLAKE3 patch](blake3-whir.patch) switches WHIR and the
transcript to the [shared hash library](proof-hash/src/lib.rs) and
exposes the verifier's deferred row checks for the recursive circuit.
The [host multiplication patch](host-clmul.patch) adds an optional
hardware path to the verifier after the BLAKE3 changes. The
[GPU Merkle patch](gpu-merkle.patch) keeps each codeword in a page-aligned
buffer and hashes its leaves on the Apple GPU through the
[metal crate](metal/src/lib.rs); see [GPU.md](GPU.md).
The [cursor](tape-cursor.patch), [scalar](tape-scalar.patch) and
[digest](tape-digest.patch) patches route verification and replay through the
[portable readers](compact/src/lib.rs).
The [v5 adapter](src/flat/v5/ood.rs) uses the same extracted controller
for the first commitment and every nonfinal WHIR commitment.
See [proof transport](../verification/compact/v5/FULL.md#proof-transport) for the exact scope.
[SME.md](SME.md) describes the first sumcheck rounds on the Arm matrix unit, and its kernel's Z3 proof.
`--low-memory 1` or `2` trades time for memory (4.4, 2.7 or 2.1 GiB for 1,024 signatures); ARM64.md has the tables.

**Run the prover as one long-lived process and prove sequentially.** A
fresh process pays about 0.1 s of page faults and GPU setup per proof;
`flat prove-many` (or any host that keeps the process) proves the same
1,024 signatures in 0.53 s against 0.63 s, with the lowest latency per
vote and one tier's memory. `prove-many --jobs K` can keep K proofs in
flight, but it adds only a few percent of throughput, doubles each
proof's latency and the memory, and is off unless asked for: use it only
when proofs arrive faster than one every half second and no single one is
waited on.
See [ARM64 benchmarks](ARM64.md).
Rerun `./setup.sh` after updating
the branch to bring an existing checkout up to date.
Set `LEANVM_SOURCE` to a local Git checkout containing that commit for
offline use. Cargo path overrides are scoped to this package. The separate
legacy `../lean` experiments retain their own upstream revision.

For a longer build that enables whole-program optimization, use
`cargo build --locked --profile release-lto --bin crosslink-engine`.
The binary is `target/release-lto/crosslink-engine`. The standard
`release` profile keeps its original settings.

The lane patch only changes proving. It reuses low-coordinate evaluations
of the commitment, hash and wiring claims. [The benchmark](RATES.md#reusing-lane-evaluations)
compares both paths with the same transcript and the same verifier.
