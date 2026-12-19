# Experimental Crosslink fat pointers

This branch uses leanVM to prove BLINCS-128 votes. The Rust host generates
witnesses for the zkDSL program in [lean/guest](lean/guest). Verification
takes a vote, roster length, 32-byte ordered roster commitment, 1024-bit
signer bitmap and a single recursive proof. Pin the vote and roster from
consensus. Key uniqueness is a roster admission requirement. This is an
unaudited research prototype with no zero knowledge requirement.

Run from this directory on a modern CPU with a recent stable Rust compiler.
Use the included deterministic test batch only for development.

```sh
cd lean
cargo test --locked --release
cargo run --locked --release -- verify tests/vectors/pair.public tests/vectors/pair.proof
cargo run --locked --release -- prove tests/vectors/pair.batch /tmp/pair.proof
cargo test --locked --release --test aggregate -- --ignored --nocapture
```

The last test proves a fresh pair using separate workers' files. To generate
a larger batch from the project directory, run
`cargo run --release --manifest-path statement/Cargo.toml --example fixture -- 1024 /tmp/v.batch /tmp/v.public`.
The `check BATCH` command performs native validation alone.

## How the proof works

* Each signature needs 560 BLAKE3 compressions plus one to bind the vote
  to the full public key. Five independent proofs each check 113 calls.
  Four extra slots repeat a valid call. Each record authenticates all
  36 words including the counter, length, flags and eight output words.
* A signed entry verifies the five proofs, looks up the calls in its own
  execution of FORS, WOTS and the hypertree, and checks the public key.
  An unsigned entry contributes its weight only to the total. Padding is
  constrained to positions after the declared roster length.
* A parent verifies two children for specific left and right indices with
  equal widths. It recomputes the roster and bitmap roots and sums stake.
  The root proves that three times signed stake exceeds twice total stake.
  The verifier recomputes the bitmap digest and checks the final deferred
  bytecode evaluation. All levels bind the same program and vote identity.

A worker can run `group BATCH ENTRY GROUP DIR` for each zero-based group
0 through 4, then `join BATCH ENTRY 1 DIR` once those files exist.
Use `join BATCH START WIDTH DIR` up the tree with doubled widths and
aligned starts. A worker can also prove a whole subtree directly with
`subtree BATCH START WIDTH DIR`. Each step checks its inputs. Use a fresh
directory and schedule parents after all child files are complete. Workers
currently require the batch file. A verifier only needs the public statement
and the root file `node-0-WIDTH`.

See [measurements](BENCHMARKS.md), [Clean proofs and their scope](formal/README.md)
and [upstream source attribution](lean/UPSTREAM.md).
