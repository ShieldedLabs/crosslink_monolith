# The toy prover in zebrad

PLAN.md section 8: zebrad takes TFC certificates in a hash-based form, and a recursive proof of
the first `n` of them stands in for their signatures when a node syncs.

## What is in

- **Certificate format** (`librustzcash/zcash_primitives/src/bft.rs`). `FatPointerToTFC` gains
  `zk: Option<ZkCertificate>`: a bitmap over the roster's seats, `R` (the Merkle root over the
  seats' signature hashes), and the signatures as `(seat, 1,668 bytes)` entries, which a node may
  drop ("stripped"). On the wire the zk form is the 44 template bytes, then a `u16` whose top bit
  marks it (`0x8000`, plus `0x4000` and the entry count when entries follow), the bitmap and `R`.
  Ed25519 certificates read and write as before.
- **What hashes commit to.** `write_committed` writes the zk form without its entries. The TFC hash
  (`From<&TFC> for TFCHash`) and the header's `fat_pointer_signatures_digest` use it, so stripping
  a certificate changes no hash and no header. For Ed25519 certificates `write_committed` is the
  old serialization, so every existing hash is unchanged.
- **Checking** (`zebra-state/src/new_network/zkp.rs`, called from `certificate_is_valid`). Seat
  `j` signs `h2(T, pk_j)`, `T` the field digest of the vote namespace and the 44 template bytes.
  The bitmap must name only staked members and be a minimal quorum by both zebrad's threshold and
  the circuit's `3s > 2t`. With entries: seats strictly increasing and equal to the bitmap, every
  signature verifying, and the entries hashing to `R`. Without: the certificate's tree leaf
  `h2(C, rc)` must equal leaf `h - 1` of the TFC tree proof this node checked; for a PoW block's
  pointer (`pow_pointer_is_valid`, from `admit_fat_pointer`), it may instead be any leaf of the
  PoW tree proof this node checked.
- **Two trees** (`zkp::Tree`). A TFC is certified twice, by its child's parent link and by each
  PoW block's fat pointer, and the two may name different quorums. The TFC tree: leaf `i` is the
  certificate of BFT height `i + 1` as height `i + 2` names its parent, which is also the
  certificate a peer serves for that height. The PoW tree: leaf 0 is a fixed marker certificate
  (`pow_marker_leaf`, one stand-in seat over a fixed message), then one leaf per final PoW block
  whose pointer's committed form (template, bitmap, `R`, `r_b`) differs from its parent block's
  (`adds_pow_leaf`), in block order. A block repeating its parent's pointer adds none, stripped or
  not. The PoW tree is checked by membership: the node has no cheap count of a block's differing
  ancestors, and the leaf binds the TFC id, height, round, bitmap, `R` and the roster commitment
  the node computes itself.
- **Proof message** `ZKP_PROOF` (`0x47`): the tree (`0` TFC, `1` PoW), `n`, seat count, the
  compressed Nova proof, and the `n` leaves. The node checks the proof against the leaves' tree
  root and keeps the leaves, one set per tree. A proof whose leaves disagree with ones already held
  for its tree is refused, before its proof is verified. Both trees use the same circuit, so the
  proof alone cannot tell them apart: a PoW tree proof must start with the marker leaf and a TFC
  tree proof must not.
- **Prover** (`zkp::Prover`, `zkp::step_witness`): extends one tree's recursive proof one
  certificate at a time with `crosslink_zkp`'s circuit, unchanged, and writes the proof message. A
  PoW tree prover proves the marker first, and `prove_pow_block` feeds it final PoW blocks in
  order, proving only the pointers that add a leaf.
- **Seats.** The circuit is fixed per network: its `active_roster_max_n` seats (at most 16), empty
  seats padded with zero keys and stakes.

## Tests

- `zkp.rs` unit tests (random, seed printed as `ZKP_SEED`, replay with that variable): format
  round trip and truncation for full and stripped certificates, committed bytes unchanged by
  stripping; each defect alone refused (a signature byte, a dropped signer, a bitmap bit, `R`, an
  entry's seat, the TFC id, the namespace, a non-signer's stake, a signer's key, stripping with no
  proof); the step witness gives the leaf the node computes, and satisfies every constraint; a
  proof lets the stripped certificates it covers through, and a changed proof byte, a changed leaf
  or another seat count is refused, as is a covered certificate at another height or with a
  changed `R`. PoW tree: a pointer adds a leaf exactly when it differs from its parent's in
  committed form (stripped and aggregate forms never do); over a random run of final PoW blocks
  (repeats, other quorums at the same height, later heights), a pointer by another quorum than the
  parent link is taken stripped only once the PoW tree proof covers it, the TFC tree's answers are
  unchanged, each tree's proof is refused as the other's, and a changed PoW proof byte, leaf,
  bitmap, `R`, TFC id or round, or a longer PoW proof message disagreeing with the held leaves, is
  refused.
- Node tests in `zebrad/tests/crosslink.rs`, on the fresh-node-behind-its-peers scene with four
  seats: `crosslink_zkp_fresh_node_syncs_hash_based_certificates_with_their_signatures` and
  `crosslink_zkp_fresh_node_syncs_certificates_without_signatures_under_a_proof` reach the same
  decided chain and tenderlink height; `..._refuses_a_tampered_proof`,
  `..._refuses_a_proof_with_a_changed_leaf` and
  `..._refuses_certificates_without_signatures_or_proof` store nothing past the genesis.

Node results: all five pass. With signatures, the decisions message for four heights is 39,191
bytes; under the proof it is 8,171 bytes plus a 13,007-byte proof message, and the node reaches
the same decided chain (five TFCs) and tenderlink height (5). A tampered proof or a changed leaf
is refused ("the proof does not verify for these leaves"), and then height 1 is refused for want
of a valid certificate, as it is with no proof. Proving in the test: about 80 s for the first
certificate (most of it Nova's setup), under 2.5 s for each later one, 80 to 86 s to compress.
`crosslink_bft_fresh_node_behind_its_peers_runs_tenderlink_from_the_fetched_head_control` still
passes on the scene the tests now share. `crosslink_bft_round_decides_the_nodes_proposal` hangs
before its first instruction, and does so in a test binary built before this work as well.

Unit results: the four `zkp.rs` tests pass (199 s, most of it the proof test; a proof of three
certificates is a 13,007-byte message). Three zebra-state tests fail on the branch base, before
this work: `kat_bft_decisions_packet_one` and `kat_stored_tfc` still expect each carried header's
null fat pointer that #540 (76e32310) stopped writing, and `decisions_round_trip_at_any_heights`
generates carried headers with non-null fat pointers, which #540 drops.

## Stand-ins and what is next

- **Keys (@Temporary).** `zkp::signing_key` derives each finalizer's hash-based key from its
  Ed25519 public key, so anyone can sign for anyone. Only regtest takes zk certificates
  (`zkp::enable` at node start). Next: bond the hash-based public key in the first 32 bytes of
  `FinalizerAddress` (self-signature unused, staking formats unchanged) and read it from the roster.
  `zkp::blincs_key` derives each seat's BLINCS key for Epoch aggregates the same way, with the
  same limits (`EPOCH_PORT.md`).
- **Tenderlink still signs precommits with Ed25519.** Its votes are fixed 118-byte records
  (`tenderlink/src/d28/wire.rs`, `durable.rs`), so live rounds still make Ed25519 certificates.
  Next: tenderlink signs precommits with the stateful hash-based key and builds the zk certificate
  in `decision_fat_pointer` (`tenderlink/src/d28/chain.rs`).
- **Proposal signatures.** Tenderlink's proposal chunk signatures cover the block's serialized
  bytes, which hold the parent's certificate with its entries. A block served with a stripped
  parent loses them; the node drops them and stores the decision with valid round `-1`. Next:
  sign the committed bytes.
- **Who sends proofs.** Nothing makes or serves `ZKP_PROOF` yet outside tests, for either tree.
  Next: a node that holds signatures proves each new decision, and each newly final PoW block's
  pointer that adds a PoW leaf (about 4.4 s at 4 seats), and answers a fresh peer with both
  compressed proofs before its decisions and blocks.
- **Stripped PoW pointers before the proof.** `admit_fat_pointer` rejects a block for good when its
  pointer fails the certificate check, and a stripped pointer that no held proof covers fails it,
  though a later proof might cover it. A syncing node must take the PoW tree proof before the
  blocks it covers.
- **Restart.** A node replaying its stored rows re-checks their signatures
  (`zebra-state/src/new_network/bft.rs`, `CHECK_SIGNATURES` for `Source::Stored`), and the proof
  it checked is held in memory only. Next: store the proof and its leaves, and let replay take
  stripped rows the stored proof covers.
- **Signer lists.** Readers that list a certificate's signers from its Ed25519 signatures
  (`delegation.rs` `fat_pointer_signers`, the GUI feed's `pos_tip_signers`, the evidence
  `other_signers` in `bft.rs`, tenderlink's decided round data) see none for a zk certificate.
  Next: read signers from the bitmap and the height's roster.
- **PoW headers** still carry whatever certificate a miner copied; a header's digest is the same
  for both forms, so a stripped one is fine there once a node has the proof.
- **Proof size.** The compressed proof is about 13 KB at four seats, against about 5 KB for three
  hash-based signatures, so a proof pays for itself after three certificates, and per-TFC proofs
  do not.
