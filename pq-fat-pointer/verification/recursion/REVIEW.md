# Recursive BLINCS proofs · Human review

**Start with REC-01 through REC-05.** Reply with an ID and your decision, or ask for a walkthrough. Every recommendation below is provisional. The implementation under review is the [v3 BLAKE3 merge](../../engine/MERGE.md) on `zkpsigs`. This queue is separate from the [58 flat audits](../register/README.md) and the [M3 flat protocol decisions](../protocol/REVIEW.md). Nothing here signs off an earlier review. See the [proof status and open assumptions](README.md).

A relay can combine two public flat proofs without ever receiving a signature. The parent verifier receives the ordered public statements and the parent bytes. It checks part of each child directly. The parent circuit must cover **every** opening and row check left out of that direct check.

## Decisions for the owner

### REC-01 · What does a parent certify? · Pending

Should a successful merge mean that **every** vote in the supplied order has its own valid quorum, even when the same vote occurs twice?

**Recommend yes.** Check the vote, roster commitment, seat count and exact signer bitmap at each position. Keep distinct signers and strict stake quorum inside each vote. Repeating a child gives no extra stake. The chain chooses rosters. Any requirement for different heights, different votes or a particular chronological sequence belongs to the caller. The proof makes no finality claim.

### REC-02 · Which recursion do we support? · Pending

Should we verify the current single layer of two to eight flat children, including mixed signer counts when the stack dimensions match?

**Recommend yes.** Start with the two-child example and quantify the result over all supported arities. Use one caller-selected profile throughout, the same stack dimension and each child’s actual lane count. The current engine does not take another parent as a child. Unbounded trees and the old zkDSL guest require separate specifications.

### REC-03 · What must an aggregator know? · Pending

Suppose a relay downloads two honestly published flat proofs and makes a new parent. Must an extractor for the relay produce the signatures, or enough information to reconstruct two independently accepted flat proofs?

**Recommend the latter.** Require an ordered, complete flat certificate for each child under the same configuration, tied to the public reduction in this parent. Require a separate composition argument to reach the underlying signature witnesses or a qualifying earlier honest issuance for each child. Keep the [flat M3-08 rule](../protocol/issued-only/README.md) intact. A mathematical existence proof alone does not supply an efficient extractor. No signature recovery from public bytes is promised.

### REC-04 · When may a previous proof be credited? · Pending

Should the exception for a previously issued parent require the exact configuration, ordered statements **and** proof bytes, with independent evidence of earlier honest issuance?

**Recommend yes.** Always run the verifier. A different parent built from published children is a new parent. An exact previously issued child can receive credit only at the child boundary. A re-encoding, a reordered list, or an unknown origin receives no automatic credit. A public history is a security experiment input, never a verifier shortcut.

### REC-05 · What counts as an honest failure? · Pending

Should we retain perfect completeness for every supported merge of honest children, including finite grinding, serialization, and trace limits?

**Recommend yes.** Keep the 17-bit grinding checks. A failure on supported inputs is a failed obligation. Distinguish correctness of merging already available proofs from the ability to generate those children. Require evidence that the byte and circuit limits fit every advertised profile. If that fails, bring the actual restriction back for decision.

### REC-06 · How much freedom should the encoding allow? · Pending

If the second roster is identical to the first, should the verifier accept both explicitly repeating it and reusing the first roster?

**Recommend yes for v3.** The writer prefers reuse. Require one interpretation of each accepted byte string, compare lengths, reconstruct the exact first roster and recheck it against the child statement. Bind the original flag and transmitted bytes into the parent transcript. The two encodings are different submissions for REC-04. Requiring a unique representation of every semantic claim would change the acceptance policy.

### REC-07 · Which security and implementation claims are required? · Pending

Should the parent inherit the flat classical and quantum targets and require both an independent Lean verifier and a corresponding portable Rust verifier?

**Recommend yes.** Account for the parent, all children, prior proofs and adaptive reuse together. Keep the budget and assumptions explicit. Require correspondence on malformed inputs as well as valid ones. Keep the security argument, kernel proofs, Charon/Aeneas translation, native tests and accelerated code audits separate. No zero-knowledge claim.

## Technical audit queue

Each item needs a reviewer to check that the formal statement says what the implementation and protocol require. A successful Lean check cannot make that decision. The [evidence index](README.md) maps the [exact Lean declarations](declarations.txt) to these questions. Read the assumptions alongside the result.

| ID | Question for review | Where to start | Status |
| --- | --- | --- | --- |
| REC-08 | Are the version, profile, arity, ordered statements, raw record lengths, flags, prefixes and scalar slots bound before the parent commitment? Is the entire proof consumed? | [Frame, seed and verifier](../../engine/src/flat/recursion.rs) | Pending |
| REC-09 | Does the native child walk emit one obligation per level, using the same challenges, roots, sampled positions and public continuation as standalone verification? Can a deferred check ever count as acceptance on its own? | [WHIR patch](../../engine/blake3-whir.patch) | Pending |
| REC-10 | Does the sparse tree retain every sampled position, enforce the correct left or right input at each depth, use the correct BLAKE3 keys and flags, and constrain all omitted or partial zero words? | [Tree builder](../../engine/src/flat/recursion/tree.rs) and [Rust control words](host/declarations.txt) | Pending |
| REC-11 | Do the row equations use the exact words hashed for the same child and level? Does a repeated query keep every coefficient and every final equality? | [Row split](../../formal/MergeAuth.lean) | Pending |
| REC-12 | Are all children’s equations enforced on one committed trace, with correct offsets and no cross-tree aliasing? Which argument justifies replacing all those equations with a random weighted check? | [Forest and link checks](../../engine/src/flat/recursion/tree.rs) | Pending |
| REC-13 | Can satisfying openings be serialized into actual standalone proof bytes within the flat cap, and can an honest prover construct the parent within its own limits? | [Parent writer and verifier](../../engine/src/flat/recursion.rs) | Pending |
| REC-14 | Which steps are proved about live Rust, which are about a model, and which still rely on a cryptographic assumption or testing? Can the official Lean kernel reproduce every claimed result without Leap artifacts? | [Rust projection](host/README.md) and [flat trust boundary](../rust/README.md#scope-and-trust-assumptions) | Pending |

## Recording a decision

Record the ID, reviewer, date, decision and reviewed revision. A requirement approval fixes the intended meaning. A technical sign-off must identify the proof statements, assumptions and source revision it covers. Reopen the affected technical items when those inputs change. Do not infer approval from silence or test success.
