# Packed WHIR verifier

The seven Rust modules alongside `src/lib.rs` come unchanged from
[leanVM's verifier](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16/crates/verifier/src)
under the accompanying MIT and Apache 2.0 licenses. The independent package
gives the standalone BLAKE3 prover access to WHIR verification, which
leanVM exposes only inside verification of whole VM and Keccak proofs.

The local `lib.rs` adapts the upstream stacked-opening checks to one
packed-bit evaluation plus its out-of-domain opening. It retains the
upstream field, Merkle, Fiat-Shamir, ring switch, grinding and WHIR code
and parameter tables. The commitment and transcript layout are specific to
this experiment.
