# Compact verification review

## Supporting security review

THR-01 through THR-08 requirements are agreed. The THR-01 bookmark is cleared. Extraction is an optional route to a bound. Public recipients need no receipt, signing log or raw signatures. Technical review of the statements remains open. Resume the separate [seven Metal questions](../metal/README.md#audit-queue) at M7-01.

See the [current requirements](REVIEW.md#agreed-requirements) for the implementation, application and security model.

## Agreed requirements

These decisions determine the work to be checked. No declaration, compiler, cryptographic bound or wire version has received technical sign-off. Keep the [original 58 audit packets](../register/README.md) pinned to their original meanings, including the older 32-bit stake widths. Use the [v5 changes](v5/width.patch) and [new caller proof](v5/CompactCaller.lean) alongside those packets.

| ID | Requirement |
| --- | --- |
| APP-11 | Independently pin namespace, TFC hash, BFT height, flagged precommit round, roster length and commitment. Verify the exact proof-bound bitmap, pinning it too when supplied by the block. |
| ENC-01 | Take the 44-byte vote template from the Zebra block citation. Read the namespace, ordered members and 64-bit weights from trusted state at that vote. Require an authoritative BLINCS key for each member. Keep the public statement at 238 bytes. This agrees the integration requirement only. |
| ENC-02 | Read 56 bytes per member and 80 per selected signer. Reject invalid lengths, overflow and truncation. Cap the complete flat frame at 1 MiB. Parsing grants no authority. |
| ENC-03 | Keep an independent Lean raw-witness checker for testing. Decode unambiguously, consume every byte and check vote, key, signature, commitment and quorum against the application relation. Recipients need only public inputs and the compact proof. |
| HASH-01 | Use standard BLAKE3 derive-key, keyed hashing and XOF windows over the exact application domains, lengths, flags, counters, padding, byte order and outputs. The proof transcript has its own obligations. Security assumptions remain explicit. |
| HASH-02 | Fix the requested compression input, all 336 carry words, intermediate arithmetic, outputs and dependent calls in order. A disclosed-row theorem leaves compact enforcement open. |
| HASH-03 | Wire all 561 compression calls per signature in order and compare the reconstructed root to the selected public key. Optimizations must preserve the full mathematical result. |
| HASH-04 | For each fixed witness, require exactly one accepting disclosed hash sequence iff the fat pointer is valid. Enforce the non-hash checks too, including quorum and signer uniqueness. Reject missing, extra or misconnected rows. |
| HASH-05 | Retain an independent Lean BLAKE3 reference for all application calls, check test vectors and prove agreement with the circuit. |
| HASH-06 | For every padded block prove carry-gate agreement with the independent compressor, including seven rounds, permutations, arithmetic, 336 carries and eight outputs. Track production enforcement separately. |
| HASH-07 | Prove indexed and streaming agreement on the supported domain, including empty, partial, full and multiple blocks, byte order, padding and output offsets. Check domain limits at the interface. |
| HASH-08 | Bound every application request and counter. Replacing the compressor by the reference must preserve intermediate answers in order and the final decision, even for adaptive calls. |
| SIG-01 | Cover all 6,656 signature bytes once, with prescribed field layout and address calculations. Distinct modeled verification addresses must use distinct counters. |
| SIG-02 | Verify the prescribed BLINCS-128 relation on 48-byte keys, 32-byte messages and 6,656-byte signatures. Check indices, WOTS-MT chains, traversal order and exact 16-byte root equality. Compare Rust with independent Lean and upstream vectors. |
| SIG-03 | Prove honest signing correctness for every supported key seed, message and randomizer. Separate unforgeability, randomness, key storage and side channels. |
| SIG-04 | Require exactly the normative WOTS-MT assignment at every chain position. Prove circuit and reference agreement without alternate lengths. |
| IMP-01 | Independent Lean and translated Rust must reject together or agree on the exact end of the hints for every representable input, including malformed inputs, with 64-bit stakes. |
| IMP-02 | The independent Lean roster checker must agree with the admission specification in both directions on every input and return the correct offset. |
| IMP-03 | The direct executable Lean witness checker must agree with mathematical validity in both directions for every decoded statement and witness. Byte decoding, Rust tests and compact proofs are separate. |
| IMP-05 | The two readers must agree on rows, hint bytes and proof suffix for every representable input. Prove correct roster count, exact reconstruction by concatenation and identical rejection. |
| THR-01 | Retain the conditional theorem that suitable extraction hypotheses bound false-statement acceptance. Extraction is optional. Revised SEC-02 still requires computational soundness and aggregate unforgeability. |
| THR-02 | Transfer soundness and completeness to both Lean and Rust on representable inputs, given exact correspondence, fault-free termination, representability of supported honest outputs and the relevant generation and security premises. |
| THR-03 | Specify a combined budget in each adversary model for signature, roster binding, proof-system and other relevant failure events without assuming independence. Include extraction losses only when that technique is used. Revisit the earlier conditional theorem under revised SEC-02. |
| THR-04 | Keep the conditional consensus theorem that strictly more than one third of total stake has uncompromised endorsements under a compromise cap and the authorization premises. Keep compromise assumptions outside proof-system correctness and acceptance. |
| THR-05 | Require identical acceptance and rejection and the same completeness, soundness, aggregate unforgeability, statement binding and classical and quantum goals for both verifiers. Lean need not match production speed. Revised SEC-02 supersedes mandatory extraction. |
| THR-06 | Provide one authorization guarantee covering adaptive bitmap selection, even after observing signatures. Bind the exact submitted bitmap and vote and account jointly for the risks. No bitmap preselection is required when the chain leaves it open. |
| THR-07 | Assume honest validators limit each key to one billion signing operations across all replicas, with external accounting and rotation. Honest signature security depends on compliance. The verifier keeps no usage history and the numerical allowance still needs cryptographic justification. |
| THR-08 | Both Lean and production Rust must accept the very same honest proof bytes and public inputs for every enabled configuration. Require at least one such configuration, include failed generation and separately transfer classical and quantum guarantees. |

The [recursion requirements](../recursion/REVIEW.md) cover REC-01 through REC-14, with separate review of the seven technical declaration groups. A repeated child still carries its full roster.
