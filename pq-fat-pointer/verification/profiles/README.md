# M2.5 · Should Crosslink plan for a wider signature profile?

**Flat proofs only. Recursion excluded.** Investigation on 2026-12-20, using [f2001568](https://github.com/ShieldedLabs/crosslink_monolith/tree/f2001568508aee1a6b435253e26f32f5609264a1/pq-fat-pointer). The M2 review remains open. No suite, proof parameters, error budget or human verdict was approved here.

**Accepted direction.** Plan for a system-wide 160-bit target. Keep BLINCS-128 as the executable reference and require a complete SLINCS-160 specification before committing to migration. The [suite-parameterised Lean application and review guide](SUITES.md) records the scope of the decision and the equivalence proofs.

## Three different decisions

1. **Signature suite.** The [pinned appendix](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L785-L806) describes a wider sibling. Its wire encoding is explicitly outside the document. The sizes and operation counts below come from that appendix. Its FORS occupancy column addresses a particular signing workload. It supplies no system-wide guarantee.
2. **Proof protocol.** The [existing flat prover](../../engine/src/flat/mod.rs#L20-L63) already uses F192 for challenge arithmetic and F64 for stored words. Changing the signature suite does not select the proof protocol or its security level. A proof-only change can keep the existing signature relation and its 48-byte keys. It leaves the signature assurance question separate.
3. **End-to-end assurance.** [Vitalik’s proposal](https://ethereum-magicians.org/t/why-160-bits-should-be-ethereums-long-term-security-level/30775) makes the case for planning upgrades together. The [BLAKE3 specification](https://c2sp.org/BLAKE3@v1.0.0) states a conditional general guarantee of at least 128 bits for outputs of at least 32 bytes. That statement alone cannot certify a 160-bit Crosslink system or quantify a quantum guarantee. Neither node width nor field width settles the question.

For **either** suite, use the [current flat obligations](../protocol/issued-only/FlatIssuedGoals.lean) as the reference. Require perfect completeness for valid witnesses, binding to the caller's statement and configuration, soundness, and knowledge of all selected signatures. Under the M3-08 update only exact, independently established earlier honest issuances under the same system and configuration are exempt from fresh extraction. For each of the classical and quantum models independently, document the permitted resources, hash access, extraction semantics, failure probabilities and distribution error. Then connect those claims to signature authenticity, signing history, key-use limits and quorum authority. The 128 profile has a specified lifetime signing policy. Require an explicit policy for the wider suite. No numerical end-to-end claim has been established for either profile.

## What changes in the input

| Per signer unless indicated | BLINCS-128 | SLINCS-160, informative |
|---|---:|---:|
| Node | 16 B | 20 B |
| Public key | 48 B | 52 B |
| Signature | 6,656 B | 10,172 B |
| 1,024 raw signatures | 6.50 MiB | 9.93 MiB |
| Signature verification compressions | 560 | 711 |
| With one Crosslink binding call | 561 | 712 assumed |
| BLAKE3 calls for 1,024 signers | 574,464 | 729,088 assumed |

The current [named-roster format](../../engine/src/flat/v5/paths.rs)
uses the finalizer name in the vote binding.

## Formal verification work

The [dependency table](scope.csv) comes from the M2 kernel replay inventory. [The script](scope.py) validates the replay against the committed register and follows the exported Lean dependencies of each question. A `meaning` entry follows types and definition bodies. A `proof` entry also needs a proof body. The final columns track declared trust assumptions separately.

| Marker in a question's dependency graph | Questions reached, including proofs |
|---|---:|
| Member or vote-to-key message | 48 |
| Signature type, node type or digest selection | 45 |
| Roster input or admission | 9 |
| Extracted Rust roster model | 5 |
| Union across all four groups | **53 of 58** |

These overlapping counts guide the review. They cannot predict engineering hours or count failed proofs. In addition, 38 questions explicitly trust the signature specification and 22 refer to the key identity rule. Review questions HASH-01, HASH-02, HASH-05, HASH-06 and HASH-07 have no selected dependency. Start reuse with those BLAKE3 definitions and proofs, then recheck their input bounds at every new call site. All 58 human reviews remain pending.

* **Keep the intent of the goals.** The vote policy, signer bitmap, distinct keys, strict weighted quorum, perfect completeness and both adversary models should mean the same thing. The [profile field](../../formal/FlatContract.lean#L20-L52) selects a proof configuration. The current [application](../../formal/FlatApplication.lean) still fixes the key and signature types. A second signature suite needs its own relation or a suite parameter on that relation. Check that the caller pins the suite and reject cross-suite inputs.
* **Redo the suite-specific arguments.** BLINCS-128 already has a modeled signer correctness proof, byte decoders, examples and a 561-call trace. For the wider suite, specify the counter encoding, three-way folding, larger indices and chain positions. Recheck bounds including 128-bit integer arithmetic, signing correctness, verification traces and agreement with independent vectors. Generic BLAKE3 and stake arithmetic are candidates for reuse.
* **Repeat the implementation correspondence checks.** With unchanged four-byte stakes, the roster stride grows from 52 to 56 bytes. The 1,024-member prefix grows by 4,096 bytes. Revisit hint lengths separately. Update the [independent Lean reader](../../formal/RosterReference.lean) and the [Rust pilot](../rust/src/lib.rs), regenerate Charon and Aeneas output, and prove the same rejection and region boundaries for both. The pilot covers roster admission. Both suites still need the full compact proof specification and full verifier correspondence.

Before a suite decision, require a pinned encoding, test vectors, explicit classical and quantum claims with evidence, and verified full runs on identical hardware. Apply the same performance gates to the complete system. No benchmark alone can discharge an assurance obligation.

## Archived study

The [study revision](https://github.com/ShieldedLabs/crosslink_monolith/tree/f2001568508aee1a6b435253e26f32f5609264a1/pq-fat-pointer)
contains the original proving reproduction. Use [scope.py](scope.py) to
regenerate the dependency table from a completed M2 replay.
