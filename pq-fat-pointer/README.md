# Crosslink fat pointers

Crosslink certificates prove a BLINCS-128 stake quorum for a specific vote.
The caller supplies the expected vote and roster from trusted chain context.

- **Node integration.** The engine is built into `zebrad`, which runs it in processes of its own
  as [`zebrad certificate-proofs`](../zebra-crosslink/zebrad/src/certificate_proofs.rs), on
  compact v5 flat certificates and one-level merges with public child reductions.
  The [framed stdin/stdout interface](../zebra-crosslink/zebra-state/src/new_network/proof_program.rs)
  names no engine.
  See the [flat verifier correspondence audit](verification/compact/v5/named-roster/README.md).
- **Full two-child recursion.** The [experimental parent](verification/recursion/full/README.md)
  proves both complete v5 checks. A recipient needs only the parent, the ordered
  statements and the expected configuration. The [review queue](verification/recursion/full/REVIEW.md)
  records the circuit obligations.
- **Standalone tools.** The [engine guide](engine/README.md) shows how to generate and verify proofs locally.

See the [verification guide](verification/README.md) for formal scope and replay.
