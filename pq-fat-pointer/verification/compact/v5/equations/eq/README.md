# Native equality tables used by the flat verifier

`engine/src/checked_eq.rs` constructs the table with checked Rust vector
operations. At each level it appends the high half, then updates the low
half in place. Charon and Aeneas translate both loops and the outer loop.
`RustEqChecked.checked` proves exact agreement with the independent Lean
equality table, including each table position and the represented length.
It requires a point strictly shorter than the machine word width.

The GKR verifier selects this implementation for its gate, memory and
word tables. The shared wiring passes the table generator explicitly.
The prover continues to select its original table generator.

Pass the pq-fat-pointer root and a new output directory to `check.sh`.
Use the pinned extraction tools and the stock arithmetic proof outputs
on `LEAN_PATH`. Standard compiler, allocator and execution assumptions
apply.
