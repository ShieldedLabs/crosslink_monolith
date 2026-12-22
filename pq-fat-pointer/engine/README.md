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

## Optional VM experiment

The rest of this document describes the eight-seat `vm-prototype`
feature and the shared build setup. The optional VM has its own Keccak
opcode. Neither default command runs that guest.

This experimental backend puts the VM trace, Keccak and BLAKE3 under
one commitment and one WHIR opening. It produces a single execution
proof for a complete roster of one through eight seats. The verifier
needs the expected vote, roster commitment, seat count and bitmap.
Consensus supplies the expected statement and enforces roster admission.

In the historical measurements the [GKR reduction](src/gkr.rs) gave
a 47.2% smaller eight-vote proof than the direct reduction at similar
proving time. Both use the original BLINCS-128 signatures and BLAKE3
roster. See [measurements](../BENCHMARKS.md).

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

```sh
./setup.sh
cargo build --locked --release --features vm-prototype
cargo test --locked --release
cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 8 /tmp/e.batch /tmp/e.public
target/release/crosslink-engine gkr prove /tmp/e.batch /tmp/e.proof
target/release/crosslink-engine gkr verify /tmp/e.public /tmp/e.proof
target/release/crosslink-engine direct prove /tmp/e.batch /tmp/d.proof
target/release/crosslink-engine direct verify /tmp/e.public /tmp/d.proof
./bench.sh /tmp/e.batch /tmp/e.public 7
```

The host chooses the method. The verifier checks that choice in the
transcript. Both use log inverse rate 1. The benchmark requires GNU
time and alternates which method runs first. The deterministic test
keys are public.

### Throughput across 1,024 signatures

Run both methods on the same deterministic fixture as the recursive prover.

```sh
cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 1024 /tmp/pq-1024.batch /tmp/pq-1024.public
target/release/crosslink-engine direct throughput /tmp/pq-1024.batch
target/release/crosslink-engine gkr throughput /tmp/pq-1024.batch
```

Each process initializes once and consumes consecutive groups of eight
signed rows. Each group keeps its original vote, keys, signatures and
stake weights. It has a local roster commitment, bitmap and quorum.
The process proves and verifies each group sequentially, then discards
the proof. Warm time covers this loop. Cold time also includes setup,
file loading and checking the full input statement. The byte count sums
all 128 proofs. Use the default flat engine for a single proof bound to the original
1,024-seat commitment.

## What the guest does

The [guest](guest/leaf.py) checks the vote binding, addresses, chain
lengths, authentication paths, signer positions, stake and strict quorum.
It reads the result of each BLAKE3 compression from a fixed memory window.
The guest contains no BLAKE3 proof parser, transcript, folded-column check
or Merkle opening. Keccak still handles the public statement and bitmap.

Let N be 1,024 times the next power of two of the roster length.
The window occupies absolute VM cells [16N, 32N). The 36 little-endian
u32 words of each compression occupy nine 128-bit cells, with the high
field limb zero. Cell j of call i is at address 16N + jN + i.
The remaining seven columns are zero. Each seat has 561 signature slots.
The tail contains the binary roster in heap order. Non-signers and
padding have valid unused rows, and the final call repeats through N.

## What the proof binds

1. The patched CPU prover appends the packed trace, 256 u64 words per
   call, at an aligned offset above all original VM columns. The verifier
   derives the same offset and occupied lanes. Both bind a protocol tag
   and the call log before announcing the VM sizes. A single root and
   immediate out-of-domain sample cover the expanded stack.
2. After the original Keccak reduction, the [BLAKE3 hook](src/reduction.rs)
   uses the same Fiat–Shamir state for the batched sumcheck over calls.
   Carry bits are witness coordinates. All 10,752 carry equations and 256
   output equations are checked through their random linear combination.
3. The reduction yields one claim on the 64 bit slices of the appended
   block and three point claims on the VM memory limbs. Memory coordinates
   are the call challenges, four fresh column challenges and the fixed
   address selector. These bind the actual VM reads, including the zero
   high limb, to the same compressed inputs and outputs.
4. Keccak and BLAKE3 share one ring-switch map sampled after both sets of
   slices are fixed. Boolean high coordinates select their separate stack
   regions. Each claim gets a distinct batching power. One WHIR opening
   checks both reductions, all memory and CPU claims and the OOD claim.

## Two ways to finish the call sumcheck

**Direct** sends 11,904 folded fields. The verifier evaluates every
linear wire form and the final gate relation, samples eight word
coordinates and four memory coordinates, and derives both opening claims.
This is a useful reference for the packed circuit.

**GKR** uses the same first sumcheck, then a BLAKE3-specific product
layer and a linear wiring layer. Explicit carries let the product layer
cover all rounds in parallel. A literal round-by-round port of Keccak's
chi reduction would need a different treatment of additions and carries.
The measured GKR implementation is this hybrid with the call sumcheck.

* At gate j the product layer uses X = rho^j x, Y = y and Z = rho^j z.
  Fourteen sumcheck rounds reduce the weighted sum of XY + Z to three
  evaluations. Sending the constant and quadratic coefficient suffices
  because the previous claim fixes the sum at zero and one.
* The prover supplies both nonzero memory limb evaluations. A fresh
  challenge combines the five evaluations. A [reverse pass through
  BLAKE3](../native-blake3/src/circuit.rs) computes the corresponding
  linear weights on the folded input and carry bits, including the
  constant contribution of the IV.
* Eight more rounds reduce the weighted sum over 256 words to 64 slices.
  The verifier checks the terminal inner product and passes those slices
  into the common WHIR opening. This sends 28 + 3 + 2 + 16 + 64 = 113
  fields after the call sumcheck. The net saving in this section is
  282,984 bytes. Total proof sizes also depend on the opening paths.

## Limits

This is an unaudited prototype. Existing Clean models cover selected
constraints. They do not establish end-to-end correctness of the new
transcript, wiring transpose or PCS composition. Tests compare the
forward and transposed wiring, reject swapped valid native calls with
unchanged VM memory, check each memory limb and a ring slice, and
exercise tampering, sparse participation, padding and quorum boundaries.

The [recursive batch prover](../lean) remains the implementation for
recursive trees. Its recursive verifier expects the original stack layout
and one ring claim. To accept native leaves it needs the extended
transcript, both ring terms, the memory selectors and the new wiring
check, plus binding of each subtree's public index and stake totals.
Passing an ordinary VM proof for the lookup-only guest would omit the
compression relation. The native verifier therefore always requires
the extension. No distributed native end-to-end timing is implied.
