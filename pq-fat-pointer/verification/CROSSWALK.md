# Which Lean goals carry over?

**M2 proposal · Flat only · Recursion excluded**

The future Lean verifier and production Rust verifier should prove the **same acceptance and rejection decision**. Each implementation needs its own proof. The prior Lean results supply pieces of those arguments. The full byte-level correspondence and compact proof security claims are new obligations.

## One goal with two proofs

The [roster pilot](Admission.lean) demonstrates this approach today. [RosterSpec.Admits](../formal/RosterSpec.lean) defines a relation on two byte sequences and a positive offset. The [independent Lean reader](../formal/RosterReference.lean) returns an optional offset. The [portable Rust function](rust/src/lib.rs) returns zero on rejection. Both positive results and rejections agree under the pilot's machine assumptions. See [IMP-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-01).

The same pattern applies when callers need the bytes themselves. [RosterSpec.Parts](../formal/RosterSpec.lean) defines the three regions. The Lean reader takes the roster first. The Rust reader isolates the remaining proof first. [Admission.admit_typed](Admission.lean) connects both to the exact typed decomposition. The extracted model has a normal rejection precisely when no decomposition is possible. See [IMP-05](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-05).

These results compose with the [two-file comparison](../formal/FlatRosterComparison.lean). Given a raw batch, a caller’s expectations and a proof buffer, [Admission.compare_rosters](Admission.lean) lets the comparison use the Rust admission output. The remaining computations use Lean. This gives a concrete example of replacing one verified component while keeping the rest of the decision fixed. The proof makes no Rust correspondence claim for the caller, signatures, hints or body. See [IMP-06](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-06).

For a future compact certificate, [FlatContract.Accepts](../formal/FlatContract.lean) is the shared decision for a given system, configuration and exact request. The proposed obligations are deliberately separate.

| Who | Obligation |
| --- | --- |
| Protocol designer | Specify the actual prover, verifier, parameter policy, transcript and encoding. Prove the format conditions, completeness and security of this particular system. |
| Independent Lean implementer | Prove the Lean decision refines that specification for every supported request. Keep the implementation independent of Rust and its generated model. |
| Portable Rust implementer | Prove totality and the same decision for the extracted model on representable inputs. Give evidence for early rejection, resource use, source extraction and the build. |
| Accelerated implementation owner | Justify each extra operation and CPU dispatch choice against the portable contract for that build. |

With the relevant premises, [FlatContract.Refines.agree](../formal/FlatRefinement.lean) transfers the decision and [FlatContract.Execution.same_goals](../formal/FlatExecution.lean) transfers the completeness and security experiments to both implementations. Inspect [THR-05](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/THR-05) for the exact hypotheses. The [joint completeness theorem](../formal/FlatCoverage.lean) uses one draw from the honest prover. If both implementations meet the contract, the probability of a failure by either verifier is exactly the probability of failure in the specification. Theorems of this form can transfer properties only after establishing those properties for the chosen protocol. [IMP-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-04) remains open.

## Following a prior statement forward

| Baseline result | How M2 uses it | What still needs separate evidence |
| --- | --- | --- |
| [FlatRoster.no_overflow and strict_boundary](../formal/FlatRoster.lean) | The arithmetic bound and strict threshold remain named claims in [APP-03](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-03). [Typed members and statement fields](../formal/FlatStatement.lean) and [their encoding](../formal/RosterEncoding.lean) connect the roster arithmetic to the wire data. | A well-formed roster prefix alone says nothing about the supplied root, signatures, hints or the suffix. The caller still needs the authoritative length and root. |
| [FatPointer.Wots.digits and unrank_correct](../formal/Unrank.lean) | [SIG-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SIG-02) reuses the digit mapping and its rank invariant. [The independent position equations](../formal/WotsPlacement.lean) determine this same mapping uniquely by [SIG-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SIG-04). [SignatureSpec](../formal/SignatureSpec.lean) defines the full application signature check and [SignatureCorrectness](../formal/SignatureCorrectness.lean) proves honest signing correctness in the model. | Signature provenance, safety of external signing devices and signature unforgeability are separate requirements. |
| [FatPointer.Blake3.wires_iff](../formal/Compression.lean) | [HASH-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/HASH-02) uses the exact compression relation with 336 carries. [Blake3Agreement.gates](../formal/Blake3Agreement.lean) connects the relation to a [separate one-chunk definition](../formal/Blake3Chunk.lean). [FlatTrace.unique_iff](../formal/FlatTrace.lean) lifts this to the whole disclosed computation for a fixed witness. | Checking every disclosed row is different from proving a verifier's compact polynomial checks bind the same rows. The latter requires a protocol proof. |

## Where the 39 original modules went

The [baseline](baseline.toml) pins the original revision and digest of all 2,589 exported declarations, including proof terms and generated helpers. The register checks that these remain present and unchanged. Two generated equation lemmas also appear in `Blake3Agreement`. The exporter checks that the declarations and proof terms agree. The baseline digest keeps their original owner, `LinearWires`, and counts each name once. The role of a module describes a plan for reuse. The role of a declaration in the [browser](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#declarations) describes its actual use in this review.

| Original module group | Modules | Declarations | Current use |
| --- | ---: | ---: | --- |
| Reusable | 13 | 1,131 | Five are named for review above. Another 111 occur in transitive types or definitions and 139 more in proof terms alone. The remaining 876 are outside the present questions. |
| Requires adaptation | 20 | 1,046 | Includes arithmetic, hash protocols, wiring, ring and WHIR results. No current question relies on these as a proof of the present specification. |
| Historical | 6 | 412 | Earlier encodings, binding, assurance and recursion remain searchable. They are excluded from the reviewed flat claims. |

For example, open [the threshold theorem](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatRoster.strict_boundary/APP-03) and follow its review dependencies. Then inspect [the original decoded checker](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatRoster.check_iff). A statement can be preserved and useful to a reader without being a dependency of the current claim.

The [register algorithm](register/build.py) counts each name once in this table, prioritising named review roots, then meaning, then evidence. A declaration can have different roles for different questions. None of these counts measures how secure the system is.
