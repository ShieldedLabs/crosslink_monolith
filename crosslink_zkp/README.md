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
