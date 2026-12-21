# Formal verification of recursive BLINCS proofs

[Human review queue](REVIEW.md) · [Lean declarations by question](declarations.txt) · [Production merge](../../engine/MERGE.md)

**Scope.** One `CLB3MR03` parent over an ordered list of two to eight flat proofs. A two-child example can bundle two different 1,024-signer votes. Each vote has its own bitmap, roster and strict stake threshold. The caller supplies the statements and profile and obtains the authoritative roster from the chain. A parent carries no pooled quorum or finality claim. Another parent cannot be a child in this format. The flat review and the retired zkDSL recursion prototype have separate scopes.

**Current result.** Before the parent equations are compressed, requiring every modeled tree and row equation is equivalent to direct checking of each child's modeled openings in order, with the same supplied batch values. This holds for arbitrary adaptive continuations in the model. There is an executable, independent reader of the outer certificate. The compressed proof body remains opaque to that reader. **End-to-end recursive soundness, knowledge extraction, perfect completeness and production verifier correspondence are open.**

## How to audit the split

Use [the printed declarations](declarations.txt) to see actual hypotheses. The Lean source contains the proofs. Each numbered item in the [review queue](REVIEW.md) has its own section in the printout.

| Boundary | Checked statement | What remains outside |
| --- | --- | --- |
| [Wire format](RecFrame.lean) and [reader](RecReference.lean) | `Reader.read_iff`, `Reader.rejected` and `Reader.roundtrip` cover arbitrary byte lists under the framing rules. Only the first roster can be reused. `seed_injective` distinguishes ordered inputs **before hashing**. | Digest binding, roster truth and consumption of the opaque parent body. |
| [Planning](RecSchedule.lean) | `plan_iff` and `public_checks` require supported arity, one profile, screened statements and a common stack dimension. `ladder` checks all 60 table entries. | The rest of native child admission and derivation of the challenges from the live transcript. |
| [Tree](RecSparse.lean) and [leaf](RecCircuit.lean) | `wired_iff` and `opening_at` turn shared wires into a correctly oriented path for every original occurrence. `padding_iff` and `leaf_iff` handle omitted blocks and the leading zeros in a partial block. This uses the [Clean-backed compression relation](../../formal/MergeAuth.lean). | Physical storage, sorting, aliasing and the implementation of the BLAKE3 domains. |
| [Rust geometry](host/README.md) | Charon and Aeneas cover the complete BLAKE3 flag function and selected block and column computations. `Host.same_tag` compares the two call sites using [shared definitions](RecLayout.lean). | The projection boundary, assignment of loop inputs, memory and compiler correspondence. |
| [Projections](RecCircuit.lean) | `projected`, `batched_iff` and `individual_iff` use the same message words as the hash. They preserve repeated queries and each final equality. | Instantiation of the field, its basis, limb encoding and arithmetic implementation. |
| [Deferred walk](RecWalk.lean) | `discharge_iff` requires all deferred equations on the given openings. It preserves the next claim and terminal check, including when the batching scalar is zero. | Producing that walk from a native proof, including all native sumchecks, grinding, Fiat–Shamir and terminal checks. |
| [Forest](RecContract.lean) | `forest_iff` and `recover` compose the split over ordered lists with no silent truncation. `Own` means that suitable openings exist. | A proof of knowledge for the packed argument, witness extraction and previous-issuance accounting. |
| [Dimensions](RecCapacity.lean) | `forest_bound` gives at most 106,272 active calls for scheduled children, below the 262,144-call cap. `child_bound` gives a conservative 519,552-byte opening budget. `frame_limit` bounds the complete envelope by 9,438,192 bytes. | The actual transcript following that schedule, sizes of all prefixes, body generation and finite grinding. |
| [Composition](RecBundle.lean) | `unique_input` binds the preimage to the ordered forest. `ordered_children` requires body realization and a bridge to accepted bytes. `quorum_at` also needs the child validity premise. `assemble` requires successful generation of a bounded, accepted body. | Discharging these premises. `failure` is a deterministic case split with no bound on either event. |

The [model](RecContract.lean) exposes the remaining interfaces as parameters. A proof about every implementation satisfying an explicit premise does not show that the Rust implementation satisfies it. An existential statement about openings does not by itself give an efficient extractor.

## Rechecking the model

Use the pinned Lean version and the dependencies of [the formal project](../../formal/lakefile.toml). From this directory, supply a **new** absolute directory for each run. The optional development command requires Leap for the pinned version.

```sh
bash kernel.sh /tmp/recursive-dev leap
bash kernel.sh /tmp/recursive-official stock
cmp declarations.txt /tmp/recursive-official/audit.log
```

The stock command creates a separate Lake project, copies the Lean sources, reuses only third-party dependencies, disables the artifact cache and builds using the official toolchain. [The audit](RecAudit.lean) enumerates the definitions, proofs and opaque declarations in the recursive modules and `MergeAuth`. It checks their transitive axiom dependencies against `propext`, `Classical.choice` and `Quot.sound`. The final `leanchecker --fresh` run is independent of Leap. Kernel checking validates the declarations. Human review is still required for the meaning of the statements, the abstraction boundaries and correspondence to the deployed code.
