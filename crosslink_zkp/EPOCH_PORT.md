# The Epoch aggregator in zebrad

**Decision.** Each finalizer signs every precommit twice: the toy Winternitz signature, which the
Nova recursion proves, and BLINCS-128, which the Epoch quorum circuit proves. The certificate
commits to both signature sets, and the Epoch prover and verifier are linked into zebrad. This is
a toy stand-in until Epoch has its own recursion.

Why:

- Both provers stay as they were built and tested: the Nova step circuit, its leaf and its tamper
  tests are unchanged, and so are the Epoch quorum circuit, its tests and its Lean theorems.
- A node can take a TFC's certificate in three forms with the same hash: with signatures, with one
  Epoch aggregate proof in their place, or with neither under a Nova proof it holds.
- Linking keeps one program to run. This branch is for people to pull and try, so the setup cost
  below is acceptable.

Why the alternatives lose:

- **A Nova step over BLINCS.** Verifying one BLINCS signature takes about 4,700 BLAKE3
  compressions; at about 15,000 R1CS constraints a compression (an unmeasured estimate) that is
  about 70M constraints a signature, about 330 times the whole present step of 215,601
  constraints (also an estimate, from the circuit's shape, unmeasured on this branch). The
  recursion would stop being runnable on a laptop.
- **An Epoch circuit over Poseidon-Winternitz.** Epoch's circuits work over bits and BLAKE3;
  Poseidon on Pallas is 255-bit prime-field arithmetic, which a binary-field prover pays for
  dearly. It would also throw away the real BLINCS circuit, its tests and its Lean theorems in
  favour of the toy scheme.
- **Epoch as a separate program** serving `prove`/`verify` on stdin and stdout. It is the fallback
  had linking failed. Linking worked (below), so it was not needed.

## Part 1: Epoch inside zebrad

- **Toolchain.** The Epoch crate and epoch-joinsplit build unchanged on zebrad's Rust 1.94.0
  (Epoch pins 1.97.1). `crosslink_zkp_epoch/rust-toolchain.toml` pins 1.94.0.
- **Epoch source.** Cargo ignores a dependency's own `[patch]`, so the crate takes Epoch by path,
  `../../epoch_measure/epoch-joinsplit`, which zebrad's build reads the same way. The checkout is
  ShieldedLabs/epoch-joinsplit at dc0f1961937b4b32773eff8c93fa55faf8b69b10 with
  `crosslink_zkp_epoch/epoch_local.patch` applied, both by `prepare.sh`.
- **PCLMULQDQ.** Epoch at that revision has fast GF(2^128) multiplication only on ARM. The patch
  adds an x86 carry-less multiply detected at run time (`is_x86_feature_detected!`), and runs the
  prover's hot loops (the encoder's butterflies, the sumcheck's folds and sums) inside one
  `#[target_feature]` function each, so the multiply inlines there and the loop does not pay a
  feature check or a call per multiply. Measured on this laptop, 4 seats, Rust 1.94.0, no
  `target-cpu` in RUSTFLAGS:

  | Build | Prove, 8 workers | Prove, 1 worker | Verify, 8 workers |
  |---|---|---|---|
  | `target-cpu=native` (compile time) | 1.29 to 1.58 s | 4.9 to 5.3 s | 58 to 64 ms |
  | Run-time detection, release | 2.25 to 2.39 s | 8.2 to 9.7 s | 75 to 102 ms |
  | Run-time detection, as zebrad links it (no LTO, 256 units) | 2.46 to 3.07 s | 10.2 to 10.9 s | 78 to 91 ms |

  Run-time detection costs about 1.7 times on proving and 1.4 times on verifying, under the
  twice that would have meant putting the target feature in zebrad's flags. zebrad's
  `release-iter` profile builds `epoch-joinsplit` in one codegen unit. The portable path, for a
  CPU without PCLMULQDQ, is untested.
- **Circuit file.** `zkp::epoch_circuit` loads `quorum.iwk` once, on first use, from the path in
  `CROSSLINK_ZKP_EPOCH_CIRCUIT`, and logs how long it took. If the variable is unset or the file
  unreadable, the node refuses aggregates and takes certificates with signatures, or under the
  Nova proof, as before. Loading the 31 MB file took 114 to 250 ms in the node tests.
- **Threads.** Epoch proves and verifies in the current rayon pool, which in zebrad is its global
  pool.

## Setup

zebrad on this branch does not build without the Epoch checkout, and takes no aggregates without
the circuit file. From a clean checkout of `zkp-recursive`:

1. Rust 1.94.0 (`rustup toolchain install 1.94.0`), and Lean through elan
   (`curl https://raw.githubusercontent.com/leanprover/elan/master/elan-init.sh -sSf | sh`);
   `crosslink_zkp_epoch/lean/lean-toolchain` pins Lean 4.36.0, which elan fetches by itself.
2. `crosslink_zkp_epoch/prepare.sh`: clones epoch-joinsplit and blincs-paper into
   `../epoch_measure` beside the repository, at the pinned revisions, and applies
   `epoch_local.patch`. A checkout holding an older patch needs `git checkout .` in it first.
3. `crosslink_zkp_epoch/export.sh`: builds the Lean exporter and writes
   `crosslink_zkp_epoch/circuits/quorum.iwk` (about 31 MB) and `step.iwk`.
4. Optional: `crosslink_zkp_epoch/cargo.sh test --release` checks the BLINCS vectors and the
   circuits against corrupted witnesses.
5. Point the node at the circuit: `export CROSSLINK_ZKP_EPOCH_CIRCUIT=<repo>/crosslink_zkp_epoch/circuits/quorum.iwk`.
   The node tests find it there by themselves when the variable is unset, and fail naming
   `export.sh` when it is missing.
6. The node test, from `zebra-crosslink`:
   `cargo test --release -p zebrad --test crosslink zkp_epoch_sync_scene` (on this machine, through
   `phest.bat zebra-crosslink Release Win64 -p zebrad --test crosslink zkp_epoch_sync_scene`).

## Keys (@Temporary)

`zkp::blincs_key` derives each seat's BLINCS key from its Ed25519 public key (BLAKE3
`derive_key` to the 64-byte seed), as `zkp::signing_key` does for the Winternitz key, so anyone can
sign for anyone. Only regtest takes zk certificates (`zkp::enable`). Key generation is about
5 million compressions, about 1 s, cached per key.

## Certificate format

`ZkCertificate` (`librustzcash/zcash_primitives/src/bft.rs`) holds bitmap, `R` (Poseidon root over
the Winternitz signatures), `r_b` (BLAKE3 root over the BLINCS signatures), and one of: entries,
each seat with both signatures (1,668 and 6,656 bytes); an aggregate proof; or nothing.
Committed bytes are template, `0x8000`, bitmap, `R`, `r_b`, the same in all three forms. The count
word's `0x4000` marks entries and `0x2000` an aggregate (a `u32` length, at most 1<<18, then the
proof). Both together is refused on reading and by the checks. `zcash_primitives` holds only
bytes.

## Checking

`zkp::certificate_is_valid` first checks that the bitmap names only staked seats and is a minimal
quorum. Then:

- **Entries:** every Winternitz signature verifies and they hash to `R`; every BLINCS signature
  verifies under its seat's key over `seat_message(T_b, pk)` and they hash to `r_b`.
- **Aggregate:** only when the network has 4 seats, and no bitmap bit at or past seat 4. The node
  builds the public input itself from its own roster (BLINCS keys and stakes in `roster_fields`
  order, empty seats zero), `T_b = identity_digest(namespace, value id, height, round)` from the
  template, and `C_b = commitment(T_b, bitmap, r_b)`; the message supplies only bitmap, `r_b` and
  the proof. Then `Circuit::verify`.
- **Neither:** a Nova proof this node checked covers the leaf `h2(C, rc)`, as before.

`zkp::aggregate_certificate` turns a certificate with entries into the aggregate form. Only tests
call it.

## Open findings

- Nothing ties the two signature sets together beyond the shared bitmap: a seat could sign one
  value with Winternitz and the certificate still carry a valid BLINCS set from the same seats for
  the same template. Both sets are checked over the same template, so this matters only once the
  two keys are bonded separately.
- A stripped certificate's `r_b` is unchecked: the Nova proof covers `R` and the bitmap, and the
  TFC hash pins `r_b`'s value, not its truth.
- At 4 seats an aggregate is larger than the signatures it replaces. Measured in the node test,
  3 signers: the certificate with both signature sets is 25,090 bytes; with an aggregate in their
  place it is 80,320 to 81,280 bytes (the proof alone 80,204 to 81,164). Four such heights make a
  583 KB decisions message. Aggregates pay off only with many more seats, or once Epoch's
  recursion folds many certificates into one proof.
- zebrad on this branch needs the Epoch checkout to build and the circuit file to take aggregates.
- PLAN.md section 9's findings still hold.

## Results

- `crosslink_zkp_epoch`: its tests pass on Rust 1.94.0 with run-time detection (BLINCS vectors,
  digits, the quorum and step circuits against corrupted witnesses).
- `zkp.rs` unit tests, random with the seed printed and `ZKP_SEED` to replay, all pass: the three
  forms round-trip, every truncation is refused, committed bytes agree across forms, both forms
  together and an over-long aggregate are refused, `r_b` equals Epoch's own seat root at 4 seats,
  and a certificate is refused for each defect alone, among them a changed BLINCS signature byte,
  another seat's BLINCS signature (each with `r_b` recomputed), a changed `r_b`, and junk in place
  of an aggregate.
- zebrad node tests, one process each, all pass:
  `crosslink_zkp_fresh_node_syncs_certificates_under_epoch_aggregates` reaches decided chain
  length 5 and tenderlink height 5, as with signatures. Each of these alone stops the node at
  height 1: a changed proof byte, an aggregate of the same block at height 2, a changed `r_b`, a
  changed bitmap (another minimal quorum), an aggregate proven over the node's stake or BLINCS key
  changed, both signatures and an aggregate (the peer is dropped as malformed), and a node without
  the circuit file. The five Nova tests pass on the dual-signed scene.
- Proving an aggregate in the node test took 3.3 to 4.6 s (zebrad's `release-iter`, laptop
  loaded by the test itself).

Not checked: the portable multiply on a CPU without PCLMULQDQ; the node test's failure message
when the circuit file is missing (written, never run); zebra-state's and zebrad's other tests.

## What is next

- Nothing serves aggregates yet: a node relays certificates as it received them. Next: the
  decided-certificate path proves an aggregate once and serves it in place of the entries.
- Epoch's own recursion (the step circuit in `crosslink_zkp_epoch`) to replace Nova, after which
  the Winternitz signatures go.
- Bond the BLINCS public key in the roster in place of the derived stand-in.
