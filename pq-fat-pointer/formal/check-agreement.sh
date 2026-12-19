#!/usr/bin/env bash
# Check the pinned Lean code, guard against stale vectors, then test the same
# Rust predicates used for prover preflight. No proving toolchain is required.
set -euo pipefail
cd "$(dirname "$0")"
lake build
lake env lean --run Vectors.lean | diff -u vectors.tsv -
lake env lean --run WotsVectors.lean | diff -u wots.tsv -
cargo test --manifest-path ../blincs/Cargo.toml --lib wots_schedule_agrees_with_lean
cargo test --manifest-path ../statement/Cargo.toml --test agreement
