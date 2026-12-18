# crosslink_zkp

A toy A/B: can one fixed-size recursive proof stand in for the signatures of every trailing
finality certificate (TFC), while a node syncing from genesis still checks every block and every
TFC as it goes, with bounded lookahead?

Run it:

```text
set RUST_TEST_THREADS=1
set RUST_TEST_NOCAPTURE=1
phest.bat crosslink_zkp Release Win64
```

The whole suite takes about 15 minutes; most of it is compressions: two for the fixture's proofs,
one more after the stall in test `a`, one for the aggregate, one for the forged roster and three
for the forged leaf orders.

Each run draws a new seed and prints `TFC_SEED=<n>`; set that variable to replay a run.

## The two sides

- **Control.** A node keeps every certificate's signatures, serves them, and a syncing node checks
  each one itself. A node asked to sync from history without signatures refuses it.
- **Recursive.** Two proofs, one for each certificate tree, each saying: each of the tree's
  first `n` leaves is a certificate signed by a quorum of some roster, and its leaf `h2(C, rc)` is
  in a Merkle tree with this root. A certificate whose signatures are dropped keeps its bitmap
  and `R`, which is enough to recompute `C`. A syncing node checks both proofs once, then takes
  blocks in batches of `K`, each with the TFCs whose snapshots it brings. It works out each
  roster from the history it has validated so far, builds every leaf itself, and checks one
  Merkle range proof per tree per batch: parent-link certificates against the TFC tree's root,
  pointer certificates against the PoW tree's. A batch is kept only when all of it checks, so
  lookahead is `K` blocks. Certificates newer than a proof come with signatures and are checked
  as in the control.

Both sides are the same kind of node: each serves what it stores, and a node that synced the
recursive way can take over the proving of either tree.

## Two trees

Each TFC is certified twice, by two authors, and each author's certificates go in a tree of
their own, with its own running proof.

- **TFC tree.** Leaf `k - 1` is TFC `k`'s certificate as TFC `k + 1`'s parent link carries it
  (the proposer's choice of signers), appended once TFC `k + 1` is authenticated. TFCs reach a node
  on their own, in height order, once their snapshot block is held. No block's pointer decides
  what goes in this tree or when, so miners cannot keep a quorum out of it, and a PoW
  reorganization cannot reach it.
- **PoW tree.** One leaf per block whose pointer moves (the miner's choice of signers), in block
  order, appended once the block is final. A block that repeats its parent's pointer adds no
  leaf; the repeat must equal its parent's pointer exactly, signers included, which a node checks
  without a proof. A proof only covers leaves of final blocks, so a reorganization above finality
  never undoes one; one that reaches a final block is refused.

A TFC comes with its own decision certificate while it is the newest; that certificate is in no
hash and no tree, and is dropped once the child arrives. A TFC is authenticated by a valid own
certificate, by a child whose parent link names it, or by a block whose new pointer names it: the
pointer's certificate is one for the same decision, checked by signatures or owed to the PoW
tree's proof. A syncing node needs this third way, because a block can point at a TFC before that
TFC's child exists. Finality is the snapshot of the newest authenticated TFC, it never goes down
(a TFC stays authenticated if the block that vouched for it is reorganized away), and only that
snapshot is kept from reorganization. A body that arrives without its own certificate (a forgery,
or a TFC whose child has not come yet) is held as tentative: it locks nothing, and a body for the
same height with a valid own certificate, or a child or pointer naming another body, replaces
it. A peer serves its newest TFC with its own certificate, so an
honest sync ends on an authenticated TFC.

The same signers for the same TFC are often proven once in each tree. That costs a step each and
is accepted for now.

## Formats

- **Precommit.** Seat `j` signs `m_j = h2(T, pk_j)`. `T` is the field digest of a 32-byte namespace
  and the 44-byte identity (value id, BFT height, round).
- **Certificate.** `(roster index, signature)` entries in increasing index order, with no public
  keys; or, stored without signatures, `(round, bitmap, R)`. `R` is the Merkle root over the
  seats, a signed seat's leaf being its signature's hash and any other leaf zero. The commitment is
  `C = h2(h2(T, bitmap), R)`. A certificate must be minimal: dropping any signer loses the quorum.
- **TFC body.** BFT height, snapshot block hash, and past the first a parent link (parent id,
  round, bitmap, `R`). Its id hashes all of that, so it commits to the parent's certificate by `C`
  and to no signature byte.
- **TFC as delivered.** The body, then the parent's signatures while kept, then the TFC's own
  certificate while it is the newest.
- **Pointer.** BFT height, TFC id and a certificate; the block hash covers height, id, round and
  `C`. A pointer repeats its parent's, or moves up to any authenticated TFC or to the tentative
  body for the next BFT height. Blocks carry no TFC bodies.
- **Signature.** Winternitz with base 4: 32 message digits over the low 64 bits of `m_j`, 4
  checksum digits, chains of 3 Poseidon steps, a 16-level key tree: 1,668 bytes.
- **Equivocation evidence.** For one seat, two signatures at one height and round for different
  ids, each with its path to its certificate's `R`; it checks against the two commitments alone.
  A node without signatures names the seats from the two bitmaps.

## What is modelled

- A roster of 4 seats (the proof step takes the seat count at run time), stake-weighted quorum
  (`3 * signed > 2 * total`), roster for TFC `k` taken from the stake at TFC `k - 1`'s snapshot,
  stake that moves, and finalizers that each precommit once a TFC with a one-time key.
- The step checks every seat's message digits, chains, key path and signature hash, the bitmap,
  `R`, `C`, the quorum and the tree append. A fuzz test changes each private value of the step
  alone and requires that some constraint refuse it.
- Nova (`nova-snark` 0.76, Pallas/Vesta) as the recursive prover, compressed with Spartan. Both
  trees use the same step circuit.
- Miners who repeat one pointer for a random stretch while TFCs go on: the TFC tree and its proof
  keep growing, the PoW tree takes nothing, and a node without signatures still syncs. Random
  orders of TFC and block arrival give the same two trees. Forged proofs of real certificates in
  the wrong order (two leaves swapped in either tree, or a repeated pointer counted as a leaf) are
  refused.
- A forged newest TFC (the honest parent link, another snapshot, no own certificate or one short of
  a quorum): it never moves finality or blocks a reorganization, and the honest TFC and its child
  are still taken.

## Results

Leaves per TFC, from the two-tree run with seed 18219190504702092255 (16 blocks, 10 TFCs, miners
stalled for 4 blocks): the TFC tree has 9 leaves (0.90 a TFC, one per TFC but the newest) and the
PoW tree 5 (0.50 a TFC). Everything below this paragraph comes from the older one-tree run (seed
2730955959362774481) and is stale for two trees: the table, the proof, prover and sync sizes,
and the proving times. The step's constraint counts still hold, since the circuit is unchanged.

That run, on this laptop: 28 blocks, 14 TFCs, 17 certificates (1.21 a TFC), 11 proven. A
certificate averages 2.59 signers of 1,668 bytes. The aggregate column is a node that keeps one
compressed one-step proof a certificate in place of its signatures, worked out from the recursive
node's stripped blocks.

| | control | recursive | aggregate |
|---|---:|---:|---:|
| disk, blocks | 143,269 | 48,432 | 267,664 |
| disk, proof | 0 | 12,896 | 0 |
| disk, certificate tree | 0 | 1,024 | 0 |
| disk, total | 143,269 | 62,352 | 267,664 |
| sync, downloaded | 143,017 | 63,097 | 269,433 |

- The recursive node's blocks still hold the signatures of the 6 certificates newer than the proof.
- Proving: 4.4 s a certificate, 65 s to compress; the compressed proof is 12,896 bytes and stays that
  size as the chain grows. The prover's running proof is 15.7 MB, kept only by a node that extends it.
- The one-step aggregate is 12,896 bytes and takes 66 s to make: three times the 4.3 KB of
  signatures it would replace. So, as with Epoch, a proof a certificate costs more than the
  signatures, and only recursion pays.
- Sync download falls from 67 KB to 62 KB as the batch (lookahead) grows from 1 to 64 blocks.
- The step has 215,601 constraints at 4 seats. Changed alone, each of its 215,690 private values is
  refused by some constraint.

## What is left out

- The prover is elliptic-curve based, so the proof is not post-quantum. It stands in for Epoch.
- Key rotation, slashing, BFT rounds and timing, and the real network.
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
