# M2 decision brief

**Flat only. Recursion excluded.** The proposed contract concerns one certificate for one vote. It applies to every supported roster length from 1 through 1,024. The production engine remains unchanged.

## What approval would mean

Approve the meaning of a valid vote, the caller’s responsibilities and the goals that a later protocol must meet. Approval would authorise work on the mathematical prover, proof format and verifier specification at M3. It would grant no formal result or audit status. Protocol selection and adoption each require their own evidence.

## Read these questions first

| Decision | Recommendation | Primary review |
| --- | --- | --- |
| Which public data bind a vote? | Pin the namespace, TFC hash, positive height, precommit round, ordered roster length and root externally. Supply the signer bitmap as part of the exact public statement. Every selected signature covers the vote identity bound to its own full verification key. | [APP-11](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-11) · [APP-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-01) · [application](../formal/FlatApplication.lean) · [ENC-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/ENC-01) · [SEC-05](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-05) |
| When is the bitmap known? | Verify the exact public bitmap in every call. Allow for an aggregator choosing it with the proof. Require one joint authorisation bound for that choice. The simpler fixed-bitmap argument applies only when the caller can fix the bitmap in advance. | [SEC-07](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-07) · [conditional result](../formal/FlatBitmap.lean) |
| What counts towards quorum? | Use distinct 48-byte keys across the entire roster, positive 32-bit stakes, at least one marked position, no out-of-range bits and strict `3 × signed > 2 × total`. Keep the length separate from the padded commitment. | [APP-03](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-03) · [boundary examples](../formal/FlatExistence.lean) · [sparse examples](../formal/FlatMasks.lean) |
| What must an accepted certificate establish? | Require a valid opening for the exact public bytes. A valid opening includes the roster and every selected raw signature. Possession of signing keys, distinct people, consensus finality and privacy are outside this claim. | [APP-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/APP-04) · [extraction target](../formal/FlatGames.lean) · [PRO-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/PRO-01) |
| What if a prover forwards a previously issued certificate? | Keep strict extraction as the design target, including copied certificates. Evaluate feasibility explicitly at M3. The separate `issuedOnly` variant would exempt only an exact, previously issued statement and proof pair. It is weaker and remains unapproved. | [THR-10](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/THR-10) · [SEC-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-02) · [open goals](../formal/FlatGoals.lean) |
| Can new signing requests occur during the experiment? | Use a fixed record for a completed history. When a signing request may add an event, compare the joint distribution of the submission and the new log. Keep the initial record, vote, roster and compromise set fixed. Prove the lifetime limit holds throughout or charge any overrun to the error budget. Account for every use of the same key, including non-vote applications. | [SEC-09](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-09) · [SEC-08](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-08) · [conditional result](../formal/FlatLog.lean) |
| Which security claims need evidence? | Require completeness covering generation failure, computational and knowledge soundness, statement binding, and a separate authorisation argument. Keep separate classical and quantum semantics, query budgets and errors. Avoid a numerical claim until each term is justified. | [SEC-03](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-03) · [SEC-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-04) · [SEC-06](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-06) · [SEC-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/SEC-01) · [TRUST-02](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/TRUST-02) |
| How should implementation equivalence work? | Prove total acceptance and rejection independently for Lean and extracted Rust against the same contract. Require early rejection on lengths and separate resource evidence. Qualify each enabled configuration, portable target and accelerated path individually. | [IMP-04](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-04) · [refinement](../formal/FlatRefinement.lean) · [joint completeness](../formal/FlatCoverage.lean) · [IMP-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/IMP-01) · [TRUST-01](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#question/TRUST-01) |

## How the original Lean results fit

The [comparison with the baseline](CROSSWALK.md) identifies the original statements still in use, the new byte-level claims, and the shared goal for the two verifier implementations. The agreement theorem for the pilot is proved. The corresponding goal for complete compact certificates is open.

## Complete reading order

Start with the primary questions in the decision table above. Each row here follows the decision whose first question appears in the left column. Read the supporting questions from left to right. Together the two tables cover every question once. The [interactive brief](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#decision) links to each worksheet and offers the complete offline collection.

| First question | Supporting questions |
| --- | --- |
| APP-11 | APP-02 APP-07 HASH-01 HASH-05 HASH-06 HASH-07 |
| SEC-07 | THR-06 |
| APP-03 | APP-05 APP-06 APP-10 APP-08 THR-12 |
| APP-04 | ENC-03 IMP-03 SIG-01 SIG-02 SIG-04 SIG-03 HASH-02 HASH-03 HASH-04 HASH-08 APP-12 |
| THR-10 | THR-01 |
| SEC-09 | APP-09 THR-07 THR-09 THR-11 |
| SEC-03 | THR-03 THR-04 THR-13 |
| IMP-04 | ENC-02 IMP-02 THR-02 THR-05 THR-08 IMP-05 IMP-06 |

A design decision records the intended meaning and scope. An audit decision records a person’s independent examination of specific Lean statements, assumptions and evidence. All audit decisions remain pending.

## Assumptions to challenge

* A mathematical witness need not be the one originally submitted to a prover. Relating an extracted roster to the authoritative one requires the same external length and an argument that the commitment binds those ordered members. [The local separation premise](../formal/RosterCommitment.lean) is sufficient for that implication.
* The proposed [signing record](../formal/FlatEndorsement.lean) illustrates what endorsement could mean in a security experiment. It is external to the certificate. It records exact vote bytes and counts all signing uses across replicas. An external record must be complete and authentic. Per-key accounting and the set of compromised keys cannot be recovered from a bitmap. In an experiment with new signing events the model must authenticate the ordered log up to submission. Matching just the distribution of submissions leaves the association with signing events unconstrained.
* A [BLINCS signing input](../formal/FlatMessages.lean) is 32 bytes. An endorsement describes the 76-byte vote. Justify key separation, the two hash operations connecting the vote to that input, and authenticity for fresh messages. The detailed log comparison must cover all these uses in the same execution.
* The security experiments describe probability laws of observed classical outputs. Real programs, allowed auxiliary states, oracle access, cost accounting, extraction methods and the relation between an ideal model and BLAKE3 remain obligations. For the quantum case this includes coherent hash access and any use of quantum state by an extractor. [Transferring a knowledge claim](../formal/FlatSimulation.lean) between two experiments for the same model also requires control of the joint law with the extracted opening.
* More than one third of total stake is shared by two strict quorums on the same roster. To infer [a recorded key on both votes](../formal/FlatComparison.lean), bound the combined stake of keys compromised in either observation by one third and justify the histories in both. This does not identify who operated a key. A certificate verifier cannot establish that the votes were conflicting or that the chain should finalise either one.
* The current [Rust pilot](rust/README.md) checks the byte-level roster prefix, then returns the exact roster, hints and remaining proof. The contents of the returned regions still need authentication. Charon and Aeneas give a model of this isolated computation. Extending that work to production code requires a new extraction scope, proof, toolchain evidence and a separate plan for accelerated primitives.

## What comes next after approval

| Stage | Deliverable | Exit condition |
| --- | --- | --- |
| M3 | Select a candidate proof system and write its mathematical honest prover and byte verifier. | Record every protocol check, transcript step, encoding and assumption with measured cost. Obtain design approval again. |
| M4–M5 | Independently implement the compact verifier in Lean. | Prove both total rejection and acceptance on the supported domain. Check the same public examples and intermediate observations. |
| M6–M7 | Translate the portable production verifier, then qualify accelerated variants. | Establish correspondence to the same contract with a per-build account of trusted operations and realistic resource measurements. |
| M8 | Compose application and protocol security. | Provide explicit separate classical and quantum results, leaving any missing reduction or assumption visible. |
| M9 | Independent review. | Record evidence from designated people for exact declaration fingerprints. Preserve all decisions and changes. |
| Later | Independent and production prover implementations. | Establish separate executable prover correspondence. The mathematical prover and completeness goal already belong to M3 and M8. |

## Performance constraint for future protocol work

The [recorded Intel baseline](baseline.toml) for one flat proof with 1,024 actual signatures is 1.50025 seconds proving, 1.53398 seconds wall time, 7.0955 ms independent verification and 4.349 GiB peak RSS. These are previous measurements of the existing engine. The separate [compatibility checks](observations/README.md) reproduced both full proofs under load. The verification branch has no new performance claim.

Compare each future production candidate with this laptop profile, alternating builds under an 8 GiB limit and verifying separately. Prefer 1.5 seconds, accept up to 2 seconds, investigate above 2 seconds, require explicit review at 4 seconds and flag every proving run over 5 seconds as a failure. Report wall-time overruns separately. Lean reference implementations have no speed requirement.
