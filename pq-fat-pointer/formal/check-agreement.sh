#!/usr/bin/env bash
# Check the pinned Lean code, guard against stale vectors, then test the same
# Rust admission, unranking, encoding and native BLAKE3 compression.
set -euo pipefail
cd "$(dirname "$0")"
lake build
lake env lean Audit.lean
lake env lean --run UnrankVectors.lean | diff -u unrank.tsv -
lake env lean --run EncodingVectors.lean | diff -u encoding.tsv -
lake env lean --run FlatVectors.lean | diff -u flat.tsv -
lake env lean --run Vectors.lean | diff -u vectors.tsv -
lake env lean --run WotsVectors.lean | diff -u wots.tsv -
lake env lean --run Blake3Vectors.lean | diff -u blake3.tsv -
# Compare the live witness and linear forms without storing the full stream.
(cd ../engine && cargo run --release --locked --example compression_vectors) |
  lake env lean --run CheckCompression.lean
RUSTFLAGS='-C target-cpu=native' cargo test --release --locked --manifest-path ../native-blake3/Cargo.toml --lib clean_adder_agreement
cargo test --manifest-path ../blincs/Cargo.toml --lib wots_schedule_agrees_with_lean
cargo test --manifest-path ../statement/Cargo.toml --test agreement
cargo test --release --locked --manifest-path ../engine/Cargo.toml --lib agrees_with_lean
