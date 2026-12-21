# Signature suites for one flat Crosslink vote

**Design direction accepted on 2026-12-20.** Plan for a long-term, system-wide 160-bit security target. Keep BLINCS-128 as the executable reference. Require a complete, versioned SLINCS-160 specification before committing to migration. Recursion remains excluded.

The number describes a goal. No classical or quantum security level has been certified. The two models still need separate resource budgets, error bounds and supporting arguments. This decision neither assigns an error to a Lean goal nor authorises a particular proof protocol. The [M2 register](../register/README.md) retains all 58 pending human reviews.

**M2 design accepted on 2026-12-20.** This authorised the [M3 protocol proposal](../protocol/README.md) for flat proofs. The [M3-08 decision of 2026-12-21](../protocol/issued-only/README.md) revises the requirement for exact copies. Perfect completeness remains required. Human audits and protocol adoption remain separate decisions.

## Agreed security requirements

**SEC-02 · Aggregate unforgeability.** Under the [revised decision with REC-03](../recursion/REVIEW.md#decisions-for-the-owner), bound the chance of accepting any vote attributed to an honest roster key that did not sign that exact vote. Protect each selected signer of a flat certificate and each child of a parent, including public copies. Retain truth and statement binding. No signatures need be kept solely for later aggregation. Extraction is optional as a proof technique at both layers. The original M2 and later [`issuedOnly`](../protocol/issued-only/FlatIssuedGoals.lean#L25-L64) extraction goals are historical, stronger proof obligations. An argument using prior honest issuance still has to account for honest attribution at issuance. REC-04 allows public forwarding without receipts, provenance or child proofs. This decision approves no declaration or numerical bound.

**SEC-03 and SEC-04 · Classical and quantum soundness.** Cover the lifetime of the system, including adaptive choices based on prior certificates and repeated submissions. Require a separate argument for each adversary model. The [current experiment](../../formal/FlatGames.lean#L127-L146) records a public output. A lifetime claim still needs a model of the full history and a bound on any failure across attempts, including the resource assumptions and time horizon. The 160-bit planning target alone specifies none of these bounds.

**SEC-05 · Statement binding.** For a fixed configuration, require a negligible probability that identical proof bytes verify against two different public byte strings, even if both statements are true. Cover the entire canonical 238-byte statement, including the signer bitmap. Multiple proofs for one statement are permitted. The [binding experiment](../../formal/FlatGames.lean#L151-L155) states the failure event. A bound for the compact proof remains open.

The caller must also pin the proof version, signature suite and exact security parameters. Within one abstract system, [same_config](../../formal/FlatContract.lean#L130-L139) proves that identical accepted proof bytes determine a single version, profile and parameter string. The [configuration](../../formal/FlatContract.lean#L20-L27) has no separate suite field. The compact protocol must specify how the configuration uniquely selects the suite and prove the verifier enforces it. The disclosed checker below tests labels separately.

**SEC-06 · Roster authority.** Treat the chain as a trusted black box for the ordered validator keys and stakes applicable to the vote. Its roster-selection rules are outside the formalisation. The prover uses that roster. The [verifier’s caller](../../formal/FlatPublic.lean#L57-L86) independently pins the expected roster commitment and length from chain state. The proof must establish that the roster matches those inputs and that valid signatures from distinct selected keys cover a strict stake quorum.

The proof system must establish the same signature, bitmap and quorum properties regardless of who controls the keys. Key compromise, signer intent and consensus finality are outside its scope. The verifier takes no compromise information or signing history as input.

**SEC-07 · Aggregator-selected bitmap.** The [caller](../../formal/FlatPublic.lean#L55-L86) fixes the vote, roster length and commitment. The aggregator may choose any qualifying subset after seeing available signatures and may omit other valid signatures. The verifier must check the exact submitted bitmap as part of the public statement. Every marked position must be in range and have a valid signature for that vote. Roster keys must be distinct. Count each marked position once and only once toward the signed stake. All roster members contribute to the denominator. Signed stake must strictly exceed two thirds of total stake.

Require soundness, honest attribution of the selected signatures and statement binding for the aggregator's actual choice in both adversary models. A separate bound for each bitmap fixed in advance is insufficient. The [existing Lean model](../../formal/FlatBitmap.lean#L5-L15) also considers external authorisation. Signing history, key compromise and fairness of inclusion remain outside proof verification.

**SEC-08 · Signing during proof generation.** In both adversary models, allow the aggregator to obtain more signatures up to submission, including after proving begins, and adapt its selection to the signatures it receives. All proof-system guarantees must hold for the final submitted statement and proof. This requirement places no obligation on the prover to update a partial proof incrementally.

Recording signing times, authenticating signing histories, enforcing lifetime key-use limits and establishing signer intent are outside the proof system. The [optional signing log](../../formal/FlatLog.lean#L5-L17) supports external authorisation analysis. It is neither a witness requirement nor a verifier input.

**SEC-09 · Exact vote and signed message.** Require the proof system to enforce the canonical 76-byte vote encoding and the [specified BLAKE3 operations](../../formal/FlatApplication.lean#L25-L35), including domain separation. Derive the 32-byte vote identity from the encoded vote. Use that identity as the BLAKE3 key and the selected validator's entire public key as input. For every selected validator, enforce [BLINCS-128 verification](../../formal/FlatApplication.lean#L64-L71) under that same public key on the resulting 32-byte message.

State any required BLAKE3 security properties and BLINCS unforgeability explicitly as assumptions wherever used. Proving those primitive guarantees, establishing signer intent and preventing other applications from using the same key are outside the proof system. The [message history model](../../formal/FlatMessages.lean#L5-L16) belongs to external endorsement analysis.

**PRO-01 · Canonical parsing and acceptance.** The complete flat proof has a hard upper limit of 1 MiB (1,048,576 bytes). The 238-byte public statement is separate. Reject oversized proofs before parsing. A proof exactly at the limit still has to satisfy the enabled configuration's size limit and all other checks.

Require one canonical encoding per proof object. Consume the entire proof, reject trailing bytes and require the accepted bytes to match the canonical encoding. Reject unsupported versions, disabled configurations and any mismatch with the caller's pinned version, signature suite or security parameters. For identical inputs and configuration, verification must always terminate with the same Boolean decision. Malformed inputs must return false without panicking, crashing or hanging. The [abstract acceptance rule](../../formal/FlatContract.lean#L74-L89) and [implementation obligations](../../formal/FlatRefinement.lean#L15-L62) still require a concrete compact proof format and verified implementations.

**IMP-04 · Verifier correspondence.** Prove the independent Lean verifier and the Charon/Aeneas extraction of the portable Rust verifier each implement the [same mathematical acceptance rule](../../formal/FlatGoals.lean#L52-L64). For every configuration and every input representable at the respective interface, including malformed inputs, each must terminate with the correct Boolean result. Panics, arithmetic faults, memory-access faults and divergence all violate this requirement. Reject oversized proofs from the buffer lengths alone before reading either buffer. Prove fixed bounds on the production verifier's early rejection work and scratch space.

Use portable Rust as the production reference. Each accelerated path, including SIMD and GPU variants, needs its own [equivalence proof](../../formal/FlatRefinement.lean#L87-L99) for the relevant build and target before it can be described as formally verified. Equal Boolean results alone do not establish the resource bounds. Paths awaiting verification may remain available experimentally and must be labelled accordingly. The current extraction covers only roster admission. Full verifier correspondence remains open.

**TRUST-01 · Initial trust boundary.** Use the pinned official Lean kernel to replay proofs independently of Leap caches. [Audit transitive axiom dependencies](SuiteAudit.lean#L6-L20) and permit only `propext`, `Classical.choice` and `Quot.sound`. Reject `sorry`, extra axioms and unchecked evaluation shortcuts. Reviewers must still assess whether the statements express the intended requirements.

Trust the [translation from Rust to Lean](../rust/README.md#scope-and-trust-assumptions) through rustc, Charon and Aeneas. Pin tool versions, source, target, features and flags. Require a clean extraction to reproduce the Lean model byte for byte and prove that model implements the specification. Reproducibility alone cannot establish translation correctness.

Initially trust native compilation, including LLVM, and compare production results against the independent reference using differential tests. Treat hardware and the operating system as external assumptions. Keep the IMP-04 proof requirement for each accelerated path. State the exact source, model and target covered by any verification claim. The correspondence proof for an extracted model leaves the deployed binary outside its scope.

**TRUST-02 · Adversary and extractor models.** Require separate classical and quantum arguments. Both models allow prior certificates, preprocessing and auxiliary information, adaptive choices of statements and signer sets, signing and proving requests, and repeated attempts over the system's lifetime. The quantum model permits coherent evaluation of public hashes on superpositions. Requests to real signing and proving services and submissions to the verifier use classical bytes in both models.

Specify [resource budgets](../../formal/FlatGames.lean#L20-L64) separately for the adversary and any extractor used in the proof, including work, memory, preprocessing, advice and queries. Count quantum gates, qubits and coherent hash queries where applicable. Justify the operations each extractor can perform, including its treatment of quantum state. Review whether the [experiment](../../formal/FlatGames.lean#L121-L146) covers the intended programs and inputs. Showing that at least one program fits the budget is insufficient. State and justify any idealised hash model and its applicability to the concrete BLAKE3 implementation. The concrete semantics, numerical budgets and lifetime bounds remain open.

These decisions set design requirements. Human review of the Lean statements and evidence remains pending.

## External Crosslink assumptions for SEC-06

Crosslink separately assumes that compromised keys control at most one third of total stake. The [authorisation model](../../formal/FlatAuthority.lean#L20-L41) asks whether every selected, uncompromised key endorsed the exact vote. Given that authorisation, a faithful signing history and per-key usage limits, the [conditional Lean result](../../formal/FlatEndorsement.lean#L85-L149) derives that uncompromised endorsements cover more than one third of total stake. This inference belongs to the protocol analysis. Neither the proof system's soundness nor its acceptance rule depends on the compromise cap.

## What a reviewer should check

The [new relation](FlatSuite.lean) accepts a mathematical signature suite as a parameter. A suite supplies key and signature lengths and a relation on a key, a 32-byte message and a signature. The caller must select an approved suite separately. For example, an arbitrary predicate that always holds would give no signature assurance. The only [executable reference](BlincsReference.lean) here is BLINCS-128.

The two key theorems are [valid128](BlincsReference.lean#L44-L60) and [truth128](BlincsReference.lean#L62-L69). For every typed statement and witness, changing representations preserves validity in both directions. For every public byte string, the existence of a valid witness is unchanged. This lets us use the existing BLINCS-128 application results without assuming a new interpretation of the public inputs.

Each row below identifies the nearest [existing questions](../register/packets.toml). These supplementary statements await review. The [printed Lean types](declarations.txt) and source links cover the new work separately from the published fingerprints. All names are in the `FlatSuite` namespace.

| Related questions | Declarations to inspect | Human judgment needed |
|---|---|---|
| APP-01, APP-04 | [Suite, Row, Evidence](FlatSuite.lean#L18-L29), [message, Slot](FlatSuite.lean#L52-L61) | Does each selected key sign the same vote identity with the full key bound into the message? Should any future suite require a different message convention? |
| APP-02, APP-12, ENC-01 | [rowWire, leaf, subtree, root](FlatSuite.lean#L34-L50), [row128, row128_wire, subtree128](BlincsReference.lean#L22-L34) | Are four stake bytes in the row, eight in the leaf, the roster order, height and padding all intentional? |
| APP-03, APP-04, APP-11 | [Valid, Valid.selected_iff, Valid.signed, Valid.eligible](FlatSuite.lean#L64-L99) | Does the bitmap require exactly the selected signatures? Are all keys distinct, all weights positive and more than two thirds of total stake signed? |
| APP-04, APP-05, SEC-03, SEC-04 | [TrueBytes](FlatSuite.lean#L72-L73), [blincs128](BlincsReference.lean#L17-L20), [witness128, valid128, truth128, full128](BlincsReference.lean#L38-L75) | Is the existing application the right reference? Does the 1,024-signer existence result prevent an empty reference language? The security experiments remain open. |
| ENC-03, IMP-03, SEC-05 | [Name, check, check_iff, rejects_mismatch, disabled160](BlincsReference.lean#L78-L103) | Does the caller supply the expected suite independently? The disclosed checker must reject every unknown, mismatched or disabled selection. |

The labels are separate arguments to a Lean checker for **disclosed signatures**. They have no assigned wire values. The checker accepts only a pair of BLINCS-128 labels and a valid reference batch. It does not parse a suite identifier from a compact proof, alter the production Rust verifier or establish cryptographic separation between suites.

## Before enabling another suite

1. Pin the normative suite identifier, byte and counter layouts, signing policy, message convention, domain separation and independent positive and rejection vectors. The [profile study](README.md) records which details the informative appendix leaves open.
2. Specify and implement the new relation and decoder. Prove its byte correspondence, signer correctness, nonempty examples, boundary cases and hash trace. Recheck the caller's suite choice throughout the statement, proof protocol, extractor output and signing history.
3. Prove correspondence for the independent Lean verifier and the Rust code via Charon and Aeneas. Revisit the [affected review questions](scope.csv) and record new review fingerprints before activation.
4. Justify the complete security claims for both adversary models and qualify actual 1,024-signature proofs under 8 GiB and five seconds. The synthetic workload measurements do not qualify the wider suite.

## Checks

Leap 4.35-0.10 accepted the development modules. Official Lean 4.35.0 built the application dependencies and both new modules from local source in a separate directory. [SuiteAudit](SuiteAudit.lean) checked 72 and 51 declarations respectively, allowing only `propext`, `Classical.choice` and `Quot.sound` in their transitive axiom sets. Official `leanchecker --fresh -v SuiteAudit` passed on the supplement and its imports in a new kernel environment. The published M2 release has its own [full replay](../RESULTS.md).

The [selector tests](SuiteCases.lean) cover all nine label pairs for each of six inputs using two signed, two-member votes at different heights. They check both matching pairs, both crossed pairs and an extra byte on either file. All 54 decisions passed. The existing small application comparison passed 45 Lean/Rust decisions, 28 disclosed traces and 12 roster comparisons. All eight Rust roster tests passed. The 1,024-signer result in this cycle is a Lean existence theorem. The earlier [full proof runs](README.md#full-proof-measurements) are separate.

From `pq-fat-pointer/verification`, use the [M2 prerequisites](../README.md#reproduce-the-combined-check) and the local pinned dependency packages. Both invocations take a new absolute output directory. Only the development command requires Leap on PATH. A fresh Leap workspace can consume several GiB.

```bash
run=$(mktemp -d)
bash profiles/check.sh --leap "$run/dev"
bash profiles/check.sh "$run/official"
```

The official command disables Lake artifact reuse for the local build, clears inherited Lean and Leap paths, compares the audited statements and invokes `leanchecker --fresh -v SuiteAudit` before running the Rust and selector checks. The test adapters and review tools are outside the proved relation.
