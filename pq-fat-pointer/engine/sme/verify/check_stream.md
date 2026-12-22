# Streaming BLAKE3 assembly check

Run from `pq-fat-pointer/engine/sme` with Python 3.10+ and the Rust 1.94
Apple AArch64 target already installed. No Apple hardware or linker is
needed to inspect the emitted text. The wrapper isolates `src/stream.rs`
and forces the streaming function to be emitted. Use it for assembly
inspection only. Executing a wrapper that bypasses the runtime feature
probe would be unsafe.

```sh
tmp=$(mktemp -d)
cat > "$tmp/wrapper.rs" <<RS
pub fn available() -> bool { true }
#[path="$(pwd)/src/stream.rs"] pub mod stream;
RS
rustc +1.94.0 --edition 2024 --target aarch64-apple-darwin \
    --crate-type lib -O -Ctarget-cpu=apple-m4 --emit asm \
    "$tmp/wrapper.rs" -o "$tmp/stream.s"
python3 verify/check_stream.py "$tmp/stream.s"
```

The checker accepts multiple assembly files. Give it one per kernel variant
to check each independently. Retain the revision, compiler version, flags,
hash of `src/stream.rs`, emitted assembly and checker output with the result.

## What is checked

* Exactly one streaming kernel in the emitted text, with a 64-byte vector
  length guard and all lanes of `p0.s` active. The checker matches the
  current loop structure, block counters, flags and pointer increments.
* All 256 labeled input words in sixteen rows of one full block reach their
  corresponding message vector and lane. The model covers the two-way
  word ZIP instructions and the grouped SME2 ZIP instructions on words
  and 128-bit groups. Every source is read before any destination is written.
* Each lane uses the same 560 scalar operations. Its sixteen state words
  and sixteen message words are initially independent symbols. A second
  implementation expands seven BLAKE3 rounds using the eight G calls and
  the message permutation. Structural equality of the two expression
  graphs is checked modulo associativity and commutativity of addition
  modulo 2^32. The model keeps each XOR-rotate and its rotation distance
  exact. The arithmetic comparison covers all input words under this model.
* The final eight XORs are checked explicitly. Their sixteen lane results
  give 128 labeled digest words. The output transpose and store offsets
  must restore row order.
* Ten in-memory mutations must fail. They swap input rows or output
  registers, remove an input permutation, or change the vector-length
  guard, first or final flags, a message index, a rotation, a feed-forward
  operand or the block stride.

## Limits

The script checks one block and how it is composed with adjacent iterations
by matching instruction patterns. It assumes valid nonempty groups, legal
full-block widths, correct initial chaining words, IV and first-block flags,
valid buffers, and that the caller supplies the intended registers. It
assumes the modeled instruction semantics and an assembler that preserves
them. A different instruction schedule, register assignment or assembler
dialect may need a review of the checker.

This is a Python regression check. It does not establish the Rust caller's
safety, memory bounds, hardware support, clobbers, ABI, interrupt handling,
feature and vector-length probes, dispatch, fallback, transcript domains,
compiler correctness, final machine code, or proof-system security. The
independent Apple hardware test remains necessary. From the same directory
on an SME2 Mac, run the following with streaming enabled.

```sh
cargo test --manifest-path ../proof-hash/Cargo.toml --test stream \
    streaming_fixed_images_match_blake3 -- --ignored --exact
cargo test --manifest-path ../proof-hash/Cargo.toml --test standard
```
