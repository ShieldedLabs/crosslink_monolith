# leanVM sources

Based on [leanEthereum/leanVM at 029b584](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16).
The Rust dependencies are pinned in Cargo.toml. The internal recursion code
is adapted from crates/aggregation/src (cells, child, claim_pool, deferred,
guest, hints, placeholders and proof). guest/recursion.py contains the
recursive verification and deferred claim routines from guests/lean_ethereum.py.
The guest entry point, signature computation and statements are specific
to this experiment. See LICENSE-MIT and LICENSE-APACHE for upstream terms.
