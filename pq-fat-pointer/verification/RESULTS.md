# Flat verification checks

**Application contract under review. Recursion excluded.** The [decision brief](REVIEW.md) explains the outstanding decisions. The existing compact proof system has no end-to-end verification claim from these checks. Human review remains pending.

## Replay on 20 December 2026

Checked [source 9e788566](https://github.com/ShieldedLabs/crosslink_monolith/tree/9e788566aa65141e3f3259f2c2b517eaf4a1d87d/pq-fat-pointer) on x86-64 Linux with Lean 4.35.0. The [replay instructions](README.md) describe the pinned tools, extraction and external dependencies. The checked source identifies the proof inputs. Later changes to the browser, narrative and generated register have separate revisions.

* The fresh official Lean kernel replay of the joint library passed. The register covered 5,817 distinct declarations in 96 local modules. The individual axiom reports for all 491 named review declarations agreed with the compiler export. All 56 review questions remained pending.
* Charon and Aeneas regenerated the Rust admission reader. Independent Lean and Rust admission results agreed on 145 exact prefix lengths and 183 rejections. The extracted Aeneas model returned 134 matching offsets and 178 matching rejections on its 312 direct tests. Each successful check returned all three regions. Their concatenation reproduced the original proof in all 145 cases, including the 134 direct Aeneas successes. The public screen passed 338 of the 389 statements and rejected 51.
* The release checks traced the elaborated dependencies of 32 declarations, recorded the locked engine package graph and checked the source links for every review question.
* The WOTS-MT placement equations matched all 43 comparison cases and rejected 301 altered schedules. The two modeled BLAKE3 calculations matched the keyed and derivation cases through one chunk. The comparison with Rust covered 1,122 ordered compression calls, 16 corrupted rows and all 11,905 wire columns.
* Lean and Rust agreed on 14 accepted and 47 rejected raw witnesses, including 14 sparse cases and 12 malformed layouts. Both rejected all 12 malformed layouts. The disclosed compression plan and direct validation agreed on 28 small decoded witnesses.
* Both full votes at heights 10 and 11 were checked against the pinned digests. Each contains 1,024 BLINCS-128 signatures. The independent Lean signing run reconstructed one complete 6,656-byte signature from its public test seed, matched every byte and verified the result.

The [new split theorem](Admission.lean) relates both outcomes and all three returned regions for arbitrary representable buffers. The [caller and accountability](../formal/FlatAccountability.lean), [joint vote](../formal/FlatComparison.lean) and [simulation](../formal/FlatSimulation.lean) results are conditional. Their premises still require a concrete security argument.

The [per-case record](register/examples.tsv) lists 389 checked inputs and outcomes. The two full signed votes exercise disclosed data. They provide no compact proof benchmark or security bound. The measured production baseline and performance requirements are recorded in the [brief](REVIEW.md#performance-constraint-for-future-protocol-work).

## Archived proof accepted by the original verifier

Separately, a clean x86-64 Linux checkout of [the preserved source](https://github.com/ShieldedLabs/crosslink_monolith/tree/7cde509bb38f1cc50071a13c9f2fc0ce81f82259/pq-fat-pointer) built the default engine with Rust 1.99.1. The verifier accepted the 445,680-byte proof with the 238-byte public statement and exited successfully. Both input digests matched [the baseline](baseline.toml) and the admission example named `signed fixture`.

To repeat this interoperability check from `pq-fat-pointer/engine` at the preserved revision with the locked packages cached, run

```sh
./setup.sh
cargo build --locked --offline --release
target/release/crosslink-engine flat verify ../lean/tests/vectors/packed-1024.public tests/vectors/flat-1024.proof
```

The local executable had SHA-256 `073fb80f046012acf0cce96ed3ddc61b7a3001d7bd4cfa2e96cc48dfe10302aa`. The executable digest may vary across build environments. This single observation sits outside the one-command Lean replay. It provides no general theorem about compact verification and adds no performance measurement to the benchmark series.
