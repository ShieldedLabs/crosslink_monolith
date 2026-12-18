# crosslink_zkp

A toy A/B: can one fixed-size recursive proof stand in for the signatures of every trailing
finality certificate (TFC), while a node syncing from genesis still checks every block and every
TFC as it goes, with bounded lookahead?

Run it:

```text
phest.bat crosslink_zkp Release Win64 -- --test-threads=1 --nocapture
```

Each run draws a new seed and prints `TFC_SEED=<n>`; set that variable to replay a run.

## The two sides

- **Control.** A node keeps every certificate's signatures, serves them, and a syncing node checks
  each one itself. A node asked to sync from history without signatures refuses it.
- **Recursive.** One proof says: each of the first `n` certificates was signed by a quorum of some
  roster, and `(vote, roster, seats that signed)` triples hash into a Merkle tree with this root. A
  block whose signatures are dropped keeps one bit per seat saying who signed. A syncing node checks
  that proof once, then takes blocks in batches of `K`. It works out each roster from the chain
  it has validated so far, builds the leaves itself, and checks one Merkle range proof per batch
  against the root. A block is kept only when its whole batch checks, so lookahead is `K` blocks.
  Certificates newer than the proof come with signatures and are checked as in the control.

Both sides are the same kind of node: each serves what it stores, and a node that synced the
recursive way can take over the proving.

## What is modelled

- 4 roster seats, stake-weighted quorum (`3 * signed > 2 * total`), roster for certificate `k`
  taken from the stake at certificate `k - 1`'s snapshot, stake that moves.
- A hash-based signature shaped like LMS (Winternitz chains under a Merkle tree of one-time keys),
  with Poseidon as the hash and a 64-bit message digest.
- A block hash that commits to the signatures by their hash, so dropping them changes no hash.
- Nova (`nova-snark` 0.76, Pallas/Vesta) as the recursive prover, compressed with Spartan.

## What is left out

- The prover is elliptic-curve based, so the proof is not post-quantum. It stands in for Epoch.
- Every seat signs the same 44 bytes (value, BFT height, round). A real precommit also covers the
  signer's own public key and a namespace, so each finalizer signs different bytes; the proof step
  would check each seat over its own.
- Key rotation, slashing forks, reorgs, BFT rounds and timing, and the real network.
- The proof is outside consensus: no block commits to it.
- Parameters are toy-sized: 128 signatures per key, 64-bit digests, 10-bit proof of work.

## Epoch

Measured 2026-12-18 on this laptop (Intel i7-12700H, 20 threads, Windows 11), on
`ShieldedLabs/epoch-joinsplit` at `dc0f196`: its one circuit, an Orchard Recovery JoinSplit of
2^21 64-bit words, proven by `target/release/examples/recovery <workers> 1`, one process a sample.

Epoch's fast field arithmetic exists only for ARM. On x86 it falls back to a bit-by-bit
carry-less multiply, and one proof took 853 s on one worker. A 7-line local change makes
`clmul64` in `src/field/gf128.rs` use the x86 `pclmulqdq` instruction (the repo's field tests
pass with it); every figure below uses it. Epoch on x86 needs that change upstream or in a fork.

| Workers | Prove (s), 3 runs | Verify (ms) | Proof (bytes) | Peak memory (MB) |
|---:|---|---:|---:|---:|
| 1 | 8.45, 8.28, 8.22 | 268 to 291 | 80,556 to 80,972 | 113 |
| 4 | 2.47, 2.47, 2.41 | 74 to 79 | 80,428 to 81,260 | 117 |
| 8 | 1.81, 1.80, 1.87 | 54 to 64 | 80,588 to 81,516 | 120 |
| 16 | 1.83, 1.81, 1.74 | 60 to 74 | 80,396 to 81,196 | 132 |

Run under `run_one.sh` at 100% CPU; the prover used about 4 cores' worth at 8 workers or more.

**Hashes proven a second, H (an estimate).** The circuit holds only 66 BLAKE3 compressions, so H
is read off its size. In `lean/Circuit/Blake3.lean` a compression frame is 896 input bits, 336
32-bit additions and a 256-bit output: 11,904 witness bits, 186 words, which the chip pads to a
stride of 256 words (`minStrideLog := 8`); its about 11,000 gate rows likewise pad to 256
packets. A circuit of this size, 2^21 words and 2^21 packets, therefore holds 8,192
compressions. If proving time depends on size and not on the gate mix, H = 8,192 / 1.81 s, about
4,500 compressions a second at 8 workers. A hash-only circuit would measure it directly; none was
written.

**BLINCS verification, V.** 560 BLAKE3 compressions with chain steps pooled, 1,061 without, which
a static circuit needs unless it adds a routing network (`blincs-paper`, `BLINCS_COMPARISON.tex`
lines 397 and 513). Signature 6,656 bytes, key 48 bytes, 10^9 signatures a key.

**Verdict: viable.** Phillip's bar: 4 BLINCS signers proven within 60 s here, and a new circuit
can be built here.
1. 4 x 1,061 = 4,244 compressions, about 0.9 s, inside one proof of this size.
2. `./check prepare` ran the Lean export (`lake exe export_recovery`) and the Rust build here. A
   new circuit touches: new frames and a root beside `lean/Circuit/JoinSplit.lean`, a compile
   entry like `lean/Circuit/Recovery.lean`, an export entry like `lean/ExportRecovery.lean`,
   the `parameters` and `pack` examples, and on the Rust side `src/composition/layout.rs`,
   `src/composition/recovery.rs`, `src/recovery.rs` (public input) and `src/r1cs/witness/`.

The long-term bar, 1,000 signers in 10 s, needs 106,100 compressions a second (56,000 pooled):
about 24 times this laptop's estimated H (12 times pooled). No merging, folding or in-circuit
verifier exists in Epoch's public repositories, so recursion is still to be designed.
