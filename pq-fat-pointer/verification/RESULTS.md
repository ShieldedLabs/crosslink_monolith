# Flat verification checks

**M2 audit evidence · Recursion excluded.** The [application design](profiles/SUITES.md) and [protocol requirements](protocol/REVIEW.md) are agreed. The existing compact proof system has no end-to-end verification claim from these checks. Human audits remain pending. The [updated browser](dashboard/BROWSER.md) preserves this evidence and has a separate checksum.

## Replay on 20 December 2026

Checked [source 6ee83424](https://github.com/ShieldedLabs/crosslink_monolith/tree/6ee83424e04b1c1b21c49df4dc69bba0253d8bb9/pq-fat-pointer) on x86-64 Linux with Lean 4.35.0. The [replay instructions](README.md) describe the pinned tools, extraction and external dependencies. The checked source identifies the proof inputs. Later changes to the browser, narrative and generated register have separate revisions.

* The fresh official Lean kernel replay of the joint library passed. The register covered 5,844 distinct declarations in 97 local modules. The individual axiom reports for all 505 named review declarations agreed with the compiler export. All 58 review questions remained pending.
* Charon and Aeneas regenerated the Rust admission reader. Independent Lean and Rust admission results agreed on 145 exact prefix lengths and 183 rejections. The extracted Aeneas model returned 134 matching offsets and 178 matching rejections on its 312 direct tests. Each successful check returned all three regions. Their concatenation reproduced the original proof in all 145 cases, including the 134 direct Aeneas successes. The public screen passed 338 of the 389 statements and rejected 51.
* The release checks traced the elaborated dependencies of 35 declarations, recorded the locked engine package graph and checked the source links for every review question.
* The WOTS-MT placement equations matched all 43 comparison cases and rejected 301 altered schedules. The two modeled BLAKE3 calculations matched the keyed and derivation cases through one chunk. The comparison with Rust covered 1,122 ordered compression calls, 16 corrupted rows and all 11,905 wire columns.
* Lean and Rust agreed on 14 accepted and 47 rejected raw witnesses, including 14 sparse cases and 12 malformed layouts. Both rejected all 12 malformed layouts. The disclosed compression plan and direct validation agreed on 28 small decoded witnesses.
* Both full votes at heights 10 and 11 were checked against the pinned digests. Each contains 1,024 BLINCS-128 signatures. The independent Lean signing run reconstructed one complete 6,656-byte signature from its public test seed, matched every byte and verified the result.
* In the [13 combined trials](../formal/FlatRosterComparison.lean) native Rust admitted 11 proof buffers. Lean found four that also matched the caller and a valid disclosed batch on the very same roster. All 53,248 member bytes agreed for the full height-10 fixture. None of these comparisons authenticates the hint contents or the proof body.

The [split theorem](Admission.lean) relates both outcomes and all three returned regions for arbitrary representable buffers. The [caller and accountability](../formal/FlatAccountability.lean), [joint vote](../formal/FlatComparison.lean) and [simulation](../formal/FlatSimulation.lean) results are conditional. Their premises still require a concrete security argument.

The [per-case record](register/examples.tsv) lists 389 checked inputs and outcomes. The two full signed votes exercise disclosed data. They provide no compact proof benchmark or security bound. The measured production baseline and performance requirements are recorded in the [brief](REVIEW.md#performance-constraint-for-future-protocol-work).

## Additional compatibility checks

A separate x86-64 Linux checkout of [the preserved revision](https://github.com/ShieldedLabs/crosslink_monolith/tree/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer) regenerated both batches, public statements and flat proofs under an 8 GiB address-space limit. Each of the six files matched the local archive byte for byte and the [pinned digests](../engine/measurements/blake3/full.sha256). Five separate Rust verifier processes accepted each regenerated proof.

| Height | Signatures | Proof bytes | Proving | Process wall | Peak RSS | Median verification | Slowest verification |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 1,024 | 445,680 | 2.0470 s | 2.07 s | 4,551,460 KiB | 8.470 ms | 8.744 ms |
| 11 | 1,024 | 445,264 | 1.8032 s | 1.83 s | 4,552,856 KiB | 7.020 ms | 68.106 ms |

These are single proving runs with the default release profile while the Lean checks were running. The height-10 run exceeded two seconds. Both stayed below five seconds. The slow verification sample is retained. This exercise is outside the one-command replay and the benchmark series. It gives no performance guarantee. See the [raw observations](observations/flat-2026-12-20.txt) and [reproduction instructions](observations/README.md).

The two votes have different heights and identical roster bytes. In addition to the 13 registered trials, the Lean comparison matched the height-11 batch and returned 81,920 hint bytes and 310,096 bytes of remaining proof. Crossing the caller’s expected height in either direction rejected the submission under both bitmap policies. A shared roster does not make the votes interchangeable.

## Supplemental model executions

The [optional diagnostic](diagnostics/README.md) is separate from the release record below. It adds nine direct executions of the original translation and uses a Lean-proved equivalent reader to run all 328 admission cases. The [five equalities](diagnostics/declarations.txt) concern the test evaluator. The release's original direct test count stays at 312. Neither test makes an end-to-end compact verifier claim.

## Additional proof checkers

Four of six tools accepted the release export of all 505 named declarations. Two exhausted their reduction budget in `ApplicationTrace.identity_eval`. The [comparison](diagnostics/KERNELS.md) records the affected groups, an isolated proof rewrite and instructions for repeating both checks. The released proof terms and review status are unchanged.

## Review sensitivity

The [isolated comparison](register/README.md#check-a-change-to-the-quorum-rule) checked two copies of the real FlatStatement module with the official kernel. The immediate type and axioms of `FlatSpec.Admissible.signers_nonempty` stayed identical. A proof-only edit preserved its transitive meaning fingerprint. With the same revised proof script, changing strict quorum to inclusive quorum changed that fingerprint. Both edits changed the evidence fingerprint. Only temporary copies of the predicate were edited. No human approval was recorded.

| Temporary input | Meaning SHA-256 prefix | Evidence SHA-256 prefix |
| --- | --- | --- |
| Original statement and proof | `958839bc3bfec52e` | `b74cc141b6d5bc4b` |
| Alternative proof | `958839bc3bfec52e` | `e76e81d30f504136` |
| Alternative proof and inclusive quorum | `4a99d571cd9a1c1b` | `33add4ec1f481b09` |

The [admission constructor](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/#lean/FlatSpec.Admissible.mk/APP-03) contributes to the meaning of 42 of the 58 questions in this release. The table gives shortened diagnostics for just one declaration. The comparison checks full digests. The public review of APP-03 also covers other roots, assumptions and build inputs.

## Reproduction record

Use the [one-command replay](README.md#reproduce-the-published-release-in-one-command) from [the M2 release commit](https://github.com/ShieldedLabs/crosslink_monolith/tree/c3c4fbdbac238bd60250e15542541b31ed23af4a/pq-fat-pointer/verification). The source revision identifies the checked inputs. The review revision identifies the material used to generate the release. The last five fields use SHA-256. The inventory digest covers the canonical declaration list, including proof hashes and axiom sets. The final two digests identify the [worksheet archive](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/review-e3a38a3749757abe9be99b25a2d71f2ea47c4592.zip) and [original checksums](https://blincs-prover-notes.charmingblueberry4096.chatgpt.site/verification/m2-checksums.txt). Use a trusted copy of this record.

```toml
source = "6ee83424e04b1c1b21c49df4dc69bba0253d8bb9"
review = "e3a38a3749757abe9be99b25a2d71f2ea47c4592"
register = "e74b6ed06ff8f18f46273df35bd80bc0bc0390cb3d136442698b524a905a6249"
examples = "07cf61060df934305d8388d347bfaa353a974fc63234a5ade1fa9687e8581c12"
inventory = "6a553472a4139755c0bcd48a6dee5242a1defa43acf8c0c3703dbee9c0b51d47"
offline = "7b43e194684d260381dd75db425e303291728c4105d7d8c8d0cb20624c8b2e9c"
checksums = "c80d6aba6fa522a11b982bc52aa2315448837f245e3ec3ac3d5cc96db713765c"
```
