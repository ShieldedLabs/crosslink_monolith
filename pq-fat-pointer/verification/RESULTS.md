# Flat verification checks

**Application contract under review. Recursion excluded.** The [decision brief](REVIEW.md) explains the outstanding decisions. The existing compact proof system has no end-to-end verification claim from these checks. Human review remains pending.

## Replay on 20 December 2026

Checked [source f3ca851d](https://github.com/ShieldedLabs/crosslink_monolith/tree/f3ca851db979ef5ecfc0df4ebc0c29adbe124be2/pq-fat-pointer) on x86-64 Linux with Lean 4.35.0. The [replay instructions](README.md) describe the pinned tools, extraction and external dependencies. The checked source identifies the proof inputs. Later changes to the browser, narrative and generated register have separate revisions.

* The fresh official Lean kernel replay of the joint library passed. The register covered 5,207 distinct declarations in 85 local modules. The individual axiom reports for all 340 named review declarations agreed with the compiler export. All 43 review questions remained pending.
* Charon and Aeneas regenerated the Rust admission reader. Independent Lean and Rust admission results agreed on 145 exact prefix lengths and 183 rejections.
* Lean and Rust agreed on 14 accepted and 47 rejected raw witnesses, including 14 sparse cases. Both rejected 12 additional layout cases. The disclosed compression plan and direct validation agreed on 28 small decoded witnesses.
* Both full votes at heights 10 and 11 were checked against the pinned digests. Each contains 1,024 BLINCS-128 signatures. The independent Lean signing run reconstructed one complete 6,656-byte signature from its public test seed, matched every byte and verified the result.

The final two checks exercise disclosed data. They provide no compact proof benchmark or security bound. The measured production baseline and performance requirements are recorded in the [brief](REVIEW.md#performance-constraint-for-future-protocol-work).
