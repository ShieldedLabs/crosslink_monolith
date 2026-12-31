# Engine entry points and dependencies

The [node's proof process](../../zebra-crosslink/zebrad/src/certificate_proofs.rs) serves v5
flat proofs and partial merges. Follow [v5 verification](../engine/src/flat/v5.rs)
and the [standalone verifier audit](compact/v5/named-roster/README.md) for
the verified inputs and specified behavior. The [full-parent experiment](recursion/full/README.md)
has its own entry point and review.

The [locked Cargo graph](dashboard/engine-dependencies.tsv) covers normal
and build dependencies for x86-64 Linux with the default features.
Check it from this directory with `python3 -B -m dashboard.engine`.
Cargo package membership does not establish which functions a verifier calls.

The original M2 guide describes the [archived v3 build](https://github.com/ShieldedLabs/crosslink_monolith/blob/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification/ENGINE.md).
