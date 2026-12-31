# Native BLAKE3 proving

The engine proves BLINCS-128 stake quorums for up to 1,024 seats.
The node runs [`zebrad certificate-proofs`](../../zebra-crosslink/zebrad/src/certificate_proofs.rs),
which uses compact v5 flat proofs and merges of two to eight ordered flat proofs.
The engine builds on the node's Rust version, 1.94.
The experimental [full pair](../verification/recursion/full/README.md)
proves two complete v5 verifications.

```sh
cargo test --locked --release
```

To exercise the file-based tools with public test keys, run from this directory.

```sh
cargo build --locked --release --examples
d=$(mktemp -d)
bin=target/release/examples/compact_v5
"$bin" fixture 8 0 10 "$d/a.batch"
"$bin" prove "$d/a.batch" "$d/a.public" "$d/a.proof"
"$bin" verify "$d/a.public" "$d/a.proof"
```

See [compact_v5.rs](examples/compact_v5.rs) for merge and contextual
verification commands and [full_pair.rs](examples/full_pair.rs) for
the full parent CLI.

The [local WHIR backend](upstream/README.md) supplies field arithmetic,
commitments and openings. The default `host-products` feature enables
the verifier's carry-less multiplication intrinsics when available.
Use `--no-default-features --features jemalloc` to test the portable field
implementation. The examples and tests need `jemalloc`; the node goes without it.
