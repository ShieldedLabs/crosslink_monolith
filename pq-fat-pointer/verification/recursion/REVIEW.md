# Recursive BLINCS proofs · Human review

**Requirements REC-01 through REC-14 are agreed. All seven declaration audits remain pending.** No declaration has been signed off. The implementation under review is the [v3 BLAKE3 merge](../../engine/MERGE.md) on `zkpsigs`. This queue is separate from the [58 flat audits](../register/README.md) and the [M3 flat protocol decisions](../protocol/REVIEW.md). Nothing here signs off an earlier review. See the [proof status and open assumptions](README.md).

A relay can combine two public flat proofs without ever receiving a signature. The parent verifier receives the ordered public statements and the parent bytes. It checks part of each child directly. The parent circuit must cover **every** opening and row check left out of that direct check.

## Decisions for the owner

The links below open the corresponding declarations from the official Lean build. Approval of a requirement says what future proofs must establish. It never approves a proof or a security parameter by itself.

| ID | Decision or proposal |
| --- | --- |
| [REC-01](declarations.txt#L29) | **Agreed.** Each position certifies a separate valid vote and strict quorum. |
| [REC-02](declarations.txt#L50) | **Agreed.** Verify one layer of two to eight flat children with compatible dimensions. |
| [REC-03](declarations.txt#L79) | **Agreed.** A relay can use public children. Preserve honest attribution at every position. Extraction is optional. |
| [REC-04](declarations.txt#L179) | **Agreed.** Anyone may forward a parent. Always verify and require no provenance or child proofs. |
| [REC-05](declarations.txt#L297) | **Agreed.** Retain perfect completeness, including grinding and capacity limits. |
| [REC-06](declarations.txt#L321) | **Agreed.** Include every roster explicitly. Reject references. Version and migration remain open. |
| [REC-07](declarations.txt#L351) | **Agreed.** Carry forward the separate classical and quantum goals and the two-verifier requirement. |

### REC-01 · What does a parent certify? · Agreed

Should a successful merge mean that **every** vote in the supplied order has its own valid quorum, even when the same vote occurs twice?

**Agreed.** Check the vote, roster commitment, seat count and exact signer bitmap at each position. Keep distinct signers and strict stake quorum inside each vote. Repeating a child gives no extra stake. The chain chooses rosters. Any requirement for different heights, different votes or a particular chronological sequence belongs to the caller. The proof makes no finality claim.

### REC-02 · Which recursion do we support? · Agreed

Should we verify the current single layer of two to eight flat children, including different signer counts when both children fit the same proof layout?

**Agreed.** Start with the two-child example and quantify the result over all supported arities. Use one caller-selected profile throughout. All children must use the same stack dimension, which fixes the number of verification rounds. The number of active lanes may differ. The tests combine four and six signers in this way. The current engine does not take another parent as a child. Unbounded trees and the old zkDSL guest require separate specifications.

### REC-03 · What must an aggregator know? · Agreed

A relay needs only the ordered public flat proofs and statements. Nobody needs to retain signatures solely for later aggregation. A parent recipient needs only the ordered public statements and parent proof under the caller’s chosen profile.

**Revised [SEC-02](../profiles/SUITES.md).** Bound the probability that an accepted certificate attributes an exact vote to any honest signer who did not sign it. This applies to every position and to flat proofs, including relayed copies. Neither a relay nor a child prover must satisfy a separate extraction requirement. Extraction remains one possible proof technique. The [issuedOnly study](../protocol/issued-only/README.md) still describes how such a proof might account for exact copies. The security goal never exempts a copy from truth or honest attribution.

**What we have proved.** Given one set of satisfying private openings in order, [the Lean serializer](RecRelay.lean) rebuilds the corresponding files. It checks the number of jobs and openings and uses each child’s own prefix. Proving acceptance by the deployed verifier still requires [`Packed.NativeBridge`](RecPacked.lean) and the native schedule and size properties. This conditional reconstruction neither proves aggregate unforgeability nor obliges a relay to disclose openings.

### REC-04 · Who can forward a parent? · Agreed

Anyone can forward a parent using its proof and ordered public statements. No provenance, issuance history, child proofs or signatures are required. Always verify normally. A new parent must meet the same security guarantees regardless of whether any child was previously published.

Any issuance records are private to a security argument that uses them. This decision creates no independent extraction or receipt requirement. It does not adopt a particular internal credit rule.

**Optional proof route.** These conditions only apply if the argument uses this extraction strategy. They impose no retention rule or independent knowledge requirement. In [the candidate accounting rule](RecCredit.lean), `without_result` still requires verification even if a parent is an exact copy. `children_only` says that no number of child receipts justifies skipping parent extraction. `new_child` requires a valid roster and signatures for the child at that position if there is no exact earlier receipt for it. Establishing the origin of those receipts and providing the extraction procedure are separate tasks. This proposed rule does not change v3 verification.

### REC-05 · What counts as an honest failure? · Agreed

Should we retain perfect completeness for every supported merge of honest children, including finite grinding, serialization, and trace limits?

**Agreed.** For every supported merge of compatible honestly generated children, generation must succeed and the resulting parent must verify. Include finite 17-bit grinding, circuit capacity, proof size, serialization and arithmetic failures. A failure on supported inputs is a failed obligation. This proof remains open. Distinguish correctness of merging already available proofs from the ability to generate those children. Require evidence that the byte and circuit limits fit every advertised profile. If that fails, bring the actual restriction back for decision.

### REC-06 · What does each child carry? · Agreed

Include every roster in full, even when identical. Require its own statement and commitment check. The proposed reader would reject references and avoid reconstruction. Versioning, wire details and deployment are undecided. The [three-child test](README.md#checking-both-roster-encodings) describes current v3 behavior, where the writer prefers reuse and the reader accepts both encodings.

The 52-byte v3 rows made the maximum elision 364 KiB. With [64-bit stakes](../compact/REVIEW.md), each of up to seven repeated rosters adds at most 1,024 × 56 bytes. The maximum is **401,408 bytes (392 KiB)** before changes to headers or the parent body. The [existing frame bound](RecFrame.lean#L202) allows a separate 1 MiB for each full child reduction and another 1 MiB for the parent body. A single 1 MiB cap on the entire wire would be a different requirement. Prove the new encoding fits and repeat the transcript and end-to-end checks before migration.

### REC-07 · Which security and implementation claims are required? · Agreed

Should the parent inherit the [flat classical and quantum targets](../profiles/SUITES.md#agreed-security-requirements) and require both an independent Lean verifier and a corresponding portable Rust verifier?

**Agreed.** Require perfect completeness, classical and quantum security and aggregate unforgeability. Account for the parent, all children, prior proofs and repeated, adaptive use together. Require both an independent Lean verifier and a corresponding portable Rust verifier, with separate verification of accelerated paths. Keep the budget and assumptions explicit. The long-term 160-bit system target is a goal. The executable BLINCS-128 profile has no certified security level. Require correspondence on malformed inputs as well as valid ones. Keep the security argument, kernel proofs, Charon/Aeneas translation, native tests and accelerated code audits separate. No zero-knowledge claim.

## Examples to test the proposed decisions

| Scenario | Recommended result |
| --- | --- |
| A and B certify different heights and each has a strict quorum. | The merge checks A and B separately. Consensus decides which heights it wants. |
| A has 80% stake and B has exactly two thirds. | Reject. A cannot compensate for B. |
| An aggregator repeats A in both positions. | The proof can certify two occurrences of A. It contributes no additional stake or distinct vote. |
| A relay downloads two full child proofs, then creates a new parent. | Verify the parent and protect honest attribution at both positions. Prior publication changes neither requirement. |
| A party forwards an earlier parent with no evidence of its origin. | Verify as usual. Provenance and receipts are unnecessary. |
| The repeated roster is encoded differently. | The agreed profile rejects references even when the roster matches. Existing v3 permits them. |
| A verifier receives only parent bytes and public statements. | It should verify the parent. It has no obligation to reconstruct the child proofs or signatures. |

## Technical audit queue

### Agreed technical requirements

* **REC-08.** Require unambiguous parsing and complete consumption. Bind the version, profile, arity, ordered statements, lengths, explicit child records and all arithmetic values cryptographically. Remove the reference flag in the new format and reject trailing bytes.
* **REC-09.** Account for every standalone check with the same challenges, commitments, sampled positions and continuation. The circuit must enforce every deferred check. Any required failure invalidates the parent.
* **REC-10.** A shared Merkle path must authenticate every occurrence to the correct root. Preserve repetitions, left and right order at every depth, BLAKE3 keys and flags, and zero padding in omitted and partial words.
* **REC-11.** Use exactly the authenticated words for the corresponding child and round. Sharing must preserve each occurrence’s coefficients and every final equality.
* **REC-12.** Keep random weighted batching. Cover every equation of every child on one committed trace with correct offsets and no unintended overlap. Justify coefficient derivation and count the loss in both security budgets. The conditional local bound leaves end-to-end soundness open.
* **REC-13.** Every child must correspond to a valid standalone proof serializable within the flat cap. Recipients need never reconstruct it. All supported honest merges, including eight compatible full-size children with explicit rosters, must fit documented limits. Account for the entire envelope separately from the parent body.
* **REC-14.** Distinguish the specification, checked Lean model, implementation correspondence, tests and cryptographic assumptions in the public review. Identify exact revisions. Independently rebuild and replay affected claims with the official Lean kernel after changes. Document compiler, hardware and operating system assumptions.

### Declaration audits

Each item needs a reviewer to check that the formal statement says what the implementation and protocol require. A successful Lean check cannot make that decision. The [evidence index](README.md) maps the [exact Lean declarations](declarations.txt) to these questions. Read the assumptions alongside the result.

| ID | Question for review | Where to start | Status |
| --- | --- | --- | --- |
| [REC-08](declarations.txt#L367) | Are the version, profile, arity, ordered statements, raw record lengths, flags, prefixes and scalar slots bound before the parent commitment? Is the entire proof consumed? For the agreed successor, also require explicit rosters and reject references. | [Frame, seed and verifier](../../engine/src/flat/recursion.rs) | Pending |
| [REC-09](declarations.txt#L400) | Does the native child walk emit one obligation per level, using the same challenges, roots, sampled positions and public continuation as standalone verification? Can a deferred check ever count as acceptance on its own? | [WHIR patch](../../engine/blake3-whir.patch) | Pending |
| [REC-10](declarations.txt#L420) | Does the sparse tree retain every sampled position, enforce the correct left or right input at each depth, use the correct BLAKE3 keys and flags, and constrain all omitted or partial zero words? | [Tree builder](../../engine/src/flat/recursion/tree.rs), [Rust control words](host/declarations.txt) and [physical placement](RecPlaced.lean) | Pending |
| [REC-11](declarations.txt#L586) | Do the row equations use the exact words hashed for the same child and level? Does a repeated query keep every coefficient and every final equality? | [Row split](../../formal/MergeAuth.lean) and [physical projection](RecPlaced.lean) | Pending |
| [REC-12](declarations.txt#L672) | Are all children’s equations enforced on one committed trace, with correct offsets and no cross-tree aliasing? Which argument justifies replacing all those equations with a random weighted check? | [Forest and link checks](../../engine/src/flat/recursion/tree.rs) and [conditional bound](README.md#what-the-interactive-bound-covers) | Pending |
| [REC-13](declarations.txt#L844) | Can satisfying openings be serialized into actual standalone proof bytes within the flat cap, and can an honest prover construct the parent within its own limits? | [Parent writer and verifier](../../engine/src/flat/recursion.rs) | Pending |
| [REC-14](declarations.txt#L934) | Which steps are proved about live Rust, which are about a model, and which still rely on a cryptographic assumption or testing? Can the official Lean kernel reproduce every claimed result without Leap artifacts? | [Rust projection](host/README.md) and [flat trust boundary](../rust/README.md#scope-and-trust-assumptions) | Pending |

## Recording a decision

Record the ID, reviewer, date, decision and reviewed revision. A requirement approval fixes the intended meaning. A technical sign-off must identify the proof statements, assumptions and source revision it covers. Reopen the affected technical items when those inputs change. Do not infer approval from silence or test success.
