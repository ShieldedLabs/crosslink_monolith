# BLAKE3 compression for the Crosslink engine

The crate produces the compression witness and reduction used by the
[engine](../engine/README.md). Each call consists of 36 little-endian words:
the chaining value, padded block, counter, length, flags and claimed output.
The engine supplies the commitments, transcript and signature wiring.

Run the component checks with `cargo test --locked --release --lib` from
this directory.
