# Flat verification checks

**Application contract under review. Recursion excluded.** The [decision brief](REVIEW.md) explains the outstanding decisions. The existing compact proof system has no end-to-end verification claim from these checks. Human review remains pending.

## Replay on 20 December 2026

Checked [source 167fd51c](https://github.com/ShieldedLabs/crosslink_monolith/tree/167fd51c2619a120a468f7c1ddc2d14a533dac03/pq-fat-pointer) on x86-64 Linux with Lean 4.35.0. The [replay instructions](README.md) describe the pinned tools, extraction and external dependencies. The checked source identifies the proof inputs. Later changes to the browser, narrative and generated register have separate revisions.

* The fresh official Lean kernel replay of the joint library passed. The register covered 5,682 distinct declarations in 93 local modules. The individual axiom reports for all 453 named review declarations agreed with the compiler export. All 52 review questions remained pending.
* Charon and Aeneas regenerated the Rust admission reader. Independent Lean and Rust admission results agreed on 145 exact prefix lengths and 183 rejections. The extracted Aeneas model returned 134 matching offsets and 178 matching rejections on its 312 direct tests. The public screen passed 338 of the 389 statements and rejected 51.
* The release checks traced the elaborated dependencies of 22 declarations, recorded the locked engine package graph and checked the source links for every review question.
* The WOTS-MT placement equations matched all 43 comparison cases and rejected 301 altered schedules. The two modeled BLAKE3 calculations matched the keyed and derivation cases through one chunk. The comparison with Rust covered 1,122 ordered compression calls, 16 corrupted rows and all 11,905 wire columns.
* Lean and Rust agreed on 14 accepted and 47 rejected raw witnesses, including 14 sparse cases and 12 malformed layouts. Both rejected all 12 malformed layouts. The disclosed compression plan and direct validation agreed on 28 small decoded witnesses.
* Both full votes at heights 10 and 11 were checked against the pinned digests. Each contains 1,024 BLINCS-128 signatures. The independent Lean signing run reconstructed one complete 6,656-byte signature from its public test seed, matched every byte and verified the result.

The [per-case record](register/examples.tsv) lists 389 checked inputs and outcomes. The two full signed votes exercise disclosed data. They provide no compact proof benchmark or security bound. The measured production baseline and performance requirements are recorded in the [brief](REVIEW.md#performance-constraint-for-future-protocol-work).
