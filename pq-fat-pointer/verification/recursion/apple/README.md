# Recursive guard model

[RecGuard.lean](RecGuard.lean) and [its audit](GuardAudit.lean) extend the
archived merge model. [The original native replay and its results](https://github.com/ShieldedLabs/crosslink_monolith/tree/80c0f8cadb454818e7116d3bee6ab8ce32f998e0/pq-fat-pointer/verification/recursion/apple)
are available in the original checkout.

## What RecGuard proves

`Packed.Reads` (the reduction prefix has the counted length) and `Follows` (the deferred queries follow the public ladder) were premises of every relay, size and assembly theorem. [RecGuard](RecGuard.lean) defines a guard on walks that depends only on public data (decidable in principle; the Lean definitions use classical choice and are not executable) and proves, for every model and every planned list of statements:

* `Guard.premises_iff`. The two premises hold for a replay exactly when the guard changes none of its successful deferrals.
* `Guard.reads`, `Guard.follows`. The guarded form of any replay satisfies both, with no hypothesis on the replay.
* `Guard.no_new`, `Guard.accepted_of_guarded`. The guard never admits a deferral or a parent the original refuses.
* `Guard.accepted_iff`. Under the two premises the original and guarded verifiers accept the same parents.
* `Guard.from_openings`, `Guard.assemble`. The ordered relay and the assembly results for a guarded verifier, with `NativeBridge` for the guarded model and the body prover as the remaining premises of those kinds. Moving either to the unguarded verifier goes through `accepted_iff`, so needs both shape premises again.

This removes no assumption about the Rust code. It turns two universally quantified premises about replays into one statement of a specific form, that the native replay passes a finite public check on every successful run, which is what the agreement run measures for prefix length, depth and query count on its 10 children. The row shape and the kind of each query are part of `Fits` and are not separately asserted by that runner. Axioms: `propext`, `Classical.choice`, `Quot.sound`.
