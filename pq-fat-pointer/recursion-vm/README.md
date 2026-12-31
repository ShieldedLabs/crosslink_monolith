# One proof for a chain of certificates

A quorum proof shows that finalizers with more than two thirds of a roster's stake signed one certificate.
A chain step checks the chain's proof so far and one quorum proof, and adds the certificate's line to a list.
A chain's proof is as large as one quorum proof, whatever the chain's length.

This is an unaudited experiment. It is outside every consensus rule.

- `guest/` is the one program every proof is made by: `quorum.py` and `chain.py` are its two kinds of node.
- `src/quorum.rs` and `src/chain.rs` build their witnesses and check their proofs.
- `../certificate-list` computes the list, for whoever checks a proof.
- `cargo test --release -- --test-threads=1 --nocapture` tries random rosters, joins, lists and chains.
- `cargo run --release --example measure -- 12 40` times a chain of 40 certificates of 12 seats.

## What a chain's proof says

Its public part is the Keccak-256 hash of the list's length and the roots of its full subtrees (`List::commitment`).
It says that every line of the list is the hash of a vote, roster, signer bitmap and seat count for which a quorum proof exists.
Whoever checks it computes the lines from its own ledger, so these stay with that node:

- the roster is the right one for the vote, no finalizer sits in it twice, and no stake is zero;
- the certificates are in order, each on the one before, and none is listed twice;
- the list is the right chain's. A ledger has two, for the certificates TFCs carry and for those PoW blocks cite,
  and both use this program and line. Where the two lists are equal, one proof is true of both.

Stakes are below 2^52 zatoshis, which is more than all the ZEC there will ever be.

## Sources

Based on [leanEthereum/leanVM at 029b584](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16).
`src/{cells,child,claim_pool,deferred,guest,hints,placeholders,proof}.rs` are adapted from its `crates/aggregation/src`,
and `guest/recursion.py` from its `guests/lean_ethereum.py`. See LICENSE-MIT and LICENSE-APACHE for its terms.
