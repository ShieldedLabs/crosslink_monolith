# leanVM crates

The crates of [leanVM revision 029b584](https://github.com/leanEthereum/leanVM/tree/029b584a0d74aa62dd1868b7aabda2a5ed406f16)
that `recursion-vm`, `recursion-blake3` and `certificate-list` build on. Outside, unaudited code.

They differ from that revision in what building on Rust 1.94 needs:

- `cfg_select!` comes from `crates/rust_compat`.
- `try_update` is `fetch_update`, its name before Rust 1.95.
- `x.isolate_lowest_one()` is `x & x.wrapping_neg()`.

The tests, the benches and the prebuilt CPU tiers are left out.
See [LICENSE-APACHE](LICENSE-APACHE) and [LICENSE-MIT](LICENSE-MIT).
