# Crosslink fat pointers

Crosslink certificates prove a BLINCS-128 stake quorum for a specific vote.
The caller supplies the expected vote and roster from trusted chain context.

- **Node integration.** Build `crosslink-proofs` with
  `cargo build --manifest-path engine/Cargo.toml --locked --release --bin crosslink-proofs`.
  The [framed stdin/stdout interface](engine/src/bin/crosslink-proofs.rs) uses
  compact v5 flat certificates and one-level merges with public child reductions.
  See the [flat verifier correspondence audit](verification/compact/v5/named-roster/README.md).
- **Full two-child recursion.** The [experimental parent](verification/recursion/full/README.md)
  proves both complete v5 checks. A recipient needs only the parent, the ordered
  statements and the expected configuration. The [review queue](verification/recursion/full/REVIEW.md)
  records the circuit obligations.
- **Standalone tools.** The [engine guide](engine/README.md) shows how to generate and verify proofs locally.

See the [verification guide](verification/README.md) for formal scope and replay.
