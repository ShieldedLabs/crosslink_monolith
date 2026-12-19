#!/usr/bin/env bash
# Check the pinned Lean code, guard against stale vectors, then test the same
# Rust preflight predicates and the native BLAKE3 full adder.
set -euo pipefail
cd "$(dirname "$0")"
lake build
lake env lean --run Vectors.lean | diff -u vectors.tsv -
lake env lean --run WotsVectors.lean | diff -u wots.tsv -
lake env lean --run Blake3Vectors.lean | diff -u blake3.tsv -
RUSTFLAGS='-C target-cpu=native' cargo test --release --locked --manifest-path ../native-blake3/Cargo.toml --lib clean_adder_agreement
cargo test --manifest-path ../blincs/Cargo.toml --lib wots_schedule_agrees_with_lean
cargo test --manifest-path ../statement/Cargo.toml --test agreement
