# Experimental BLINCS-128 fat pointers

This crate proves a stake-weighted Crosslink precommit over an ordered roster of
1–1,024 seats. It uses the experimental BLINCS vote scheme from
[`crosslink_zkp_epoch`](../crosslink_zkp_epoch/README.md). It is isolated from
consensus and networking. The Crosslink draft currently specifies Ed25519 and
ML-DSA-44 for votes. Its cold key uses BLINCS. This experiment changes no wire
formats or roster limits on a live network.

**The five-second target is unmet.** See [measurements](BENCHMARKS.md).
The specialized Rust verifier runs as a guest of RISC Zero 3.2.0. The proof
backend is a general RV32IM STARK. Every BLAKE3 compression runs as guest
instructions. There is no dedicated BLAKE3 proving circuit in this version.
The code uses local CPU proving, disables developer receipts at compile time,
requires a succinct receipt at verification, and uses no Groth16 wrapper.
This is research software. It has no audit or end-to-end security proof.
The signature parameter name does not establish a security level for the
proof system. No application-level privacy guarantee is intended.

## What is authenticated

* The verifier supplies the trusted guest image ID and [public statement](statement/src/lib.rs).
  The statement contains the vote namespace, TFC hash, nonzero height,
  precommit-tagged round, seat count, 1,024-bit signer bitmap and ordered
  roster root. Bit zero of word zero denotes seat zero. Bits beyond the
  roster must be zero. The null pointer and genesis exception are outside this predicate.
* The vote digest and seat message use the exact Epoch prototype domain strings,
  field order and little-endian encoding. Each selected seat must present a
  6,656-byte BLINCS-128 signature on the BLAKE3 keyed hash of its 48-byte key,
  with the vote identity as the key. Unselected seats supply no signature.
* Active stakes are positive **32-bit integers**, encoded as zero-extended
  little-endian u64 in each roster leaf. The sum uses u64 and the strict
  comparison uses u128. The roster is padded to its next power of two with
  zero digests and zero stake. The four-seat case matches the prototype
  roster commitment. Other lengths use the same ordered binary hash.
* The consensus caller must authenticate the ordered roster and its length
  at this height, including key uniqueness and any key rotations.
  `Batch::statement` checks duplicate public keys when building a commitment.
  The proof enforces distinct roster **indices**. Never trust an arbitrary
  roster root or image ID provided by the party submitting the proof.
* A leaf covers an aligned power-of-two interval. A merge authenticates
  the exact journal of each child under the same program ID, vote, seat count
  and bitmap. The program ID is carried in each journal and checked against
  the trusted ID at the root. Thus the guest can verify itself without
  embedding its own hash in its executable.
* Every pair consists of adjacent, aligned, equal-width intervals. Each merge
  hashes left and right roster subroots and adds the signed and total stake
  separately. No partial result requires a local quorum. The full interval
  emits a distinct certificate journal only if `3 * signed > 2 * total`.
  For a four-way merge the same rule runs three times inside one guest.
  The final statement has no signature-byte commitment or stake totals.
* [Proof composition](https://dev.risczero.com/api/zkvm/composition) binds
  the child receipts via guest `env::verify` and host `add_assumption`.
  The backend resolves those claims in the recursive proof. The verifier
  accepts a single unconditional certificate. Intermediate journals and
  signatures are unnecessary for verification.

## Build

Use Rust stable for the host, a C++ toolchain, Protobuf, Python 3 and
Rustup. The guest uses the upstream Rust target with a pinned nightly and
`rust-src`. All commands below run in `pq-fat-pointer/`.

```sh
rustup toolchain install nightly-2026-01-06 --profile minimal --component rust-src
./build-guest.sh --locked
cargo build --release --locked
target/release/pq-fat-pointer image
```

Rebuild the guest before the host after any change under `guest/`,
`statement/` or `blincs/`. The host embeds the guest executable. Use the
same reviewed guest and kernel binaries across all workers. Image IDs can
depend on the build path and toolchain. Pin the ID independently at validators.

For a machine that only verifies, a stable Rust build suffices. No guest
executable, proving kernels, signing keys or Lean installation are needed.

```sh
cargo build --release --locked --no-default-features --bin pq-verify
target/release/pq-verify "$TRUSTED_IMAGE_ID" vote.public root.proof
```

### Check the included recursive proof

The two-seat [test vector](tests/vectors/) is the output of the measured
two-child merge. This command checks it without spending any time proving.
The vector's image ID is specific to the test build.

```sh
target/release/pq-verify "$(cat tests/vectors/image.txt)" tests/vectors/vote.public tests/vectors/root.proof
cargo test --release --locked --no-default-features --test receipts
```

## Exercise the system

Generate deterministic public **test keys** and valid votes for two
distinct seats. The two input files use bincode 1.3 fixed-width little-endian
encoding of `Batch` and `Statement`. Use this serializer only for controlled
experimental files. The crate supplies no network protocol.

```sh
cargo run --release --locked --manifest-path statement/Cargo.toml --example fixture -- 2 vote.batch vote.public
p=target/release/pq-fat-pointer
"$p" native vote.batch
"$p" execute vote.batch 0 1
./bench.py vote.batch vote.public 2 --jobs 1 --width 1 --fan-in 2 --out root.proof
"$p" verify vote.public root.proof
```

`native` performs parallel Rust verification and evaluates the aggregation
predicate. `execute` runs an interval in the guest and checks its journal
against native execution. Neither command creates proof bytes. `bench.py`
actually proves and verifies, starting its clock after fixture generation.
It includes worker start-up, intermediate reads and writes, and recursive
aggregation. It reports final verification separately. Keep one concurrent
proving job per memory-constrained machine. Increasing `--jobs` multiplies
the memory demand. `RAYON_NUM_THREADS` controls threads in each worker.
`PQ_SEGMENT_PO2` selects the maximum segment exponent from 16 to 20, defaulting to 19.
Smaller segments trade memory for additional recursive joins.

To distribute this same example, run the two leaf commands concurrently on
different machines, then pass only their output files to the merge worker.
The verifier uses its own public statement.

```sh
"$p" leaf vote.batch 0 1 left.proof
"$p" leaf vote.batch 1 1 right.proof
"$p" merge root.proof left.proof right.proof
"$p" verify vote.public root.proof
```

For 1,024 seats, generate a fixture with the first argument changed to
`1024`. Choose leaf width independently of fan-in. For example, width 4 and
fan-in 4 give 256 leaf tasks and 64, 16, 4 and 1 merge tasks. The CLI accepts
proof files in roster order. A coordinator can schedule each merge as soon as
its children arrive. The included local benchmark uses a barrier per level.
Avoid launching a full proof tree without first timing a leaf and a merge.

## Tests and formal boundary

```sh
cargo test --locked --release --manifest-path blincs/Cargo.toml --all-features
cargo test --locked --release --manifest-path statement/Cargo.toml
cargo test --locked --release
./formal/check-agreement.sh
```

[Clean models and Lean proofs](formal/README.md) establish seat, sum, quorum
and WOTS selection constraints, with induction for exact coverage. Rust tests
compare against the Epoch reference signer and verifier, a fixed vector,
Lean-generated cases and multiple merge shapes. The Clean circuits are
independent specifications. Agreement tests connect them to the Rust guest.
The BLINCS hash implementation, guest compiler and STARK verifier remain
outside the Lean proof.

After the two-seat benchmark, exercise seal corruption, changed public inputs,
and substitution of both the expected statement and the journal.

```sh
PQ_PUBLIC=vote.public PQ_RECEIPT=root.proof cargo test --locked --release --test receipts -- --ignored
```
