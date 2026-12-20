# M2.5 · Should Crosslink plan for a wider signature profile?

**Flat proofs only. Recursion excluded.** Investigation on 2026-12-20, using [f2001568](https://github.com/ShieldedLabs/crosslink_monolith/tree/f2001568508aee1a6b435253e26f32f5609264a1/pq-fat-pointer). The M2 review remains open. No suite, proof parameters, error budget or human verdict was approved here.

**Recommendation.** Keep BLINCS-128 as the executable reference. Before fixing the proof protocol, decide whether Crosslink requires an eventual system-wide 160-bit target. If yes, request a versioned SLINCS-160 specification and test vectors now. Keep the application goals common across suites and isolate the byte layouts. Defer a switch until a complete implementation passes the same tests. The larger workload is worth prototyping, though even its shared components took more than the preferred two seconds here.

## Three different decisions

1. **Signature suite.** The [pinned appendix](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L785-L806) describes a wider sibling. Its wire encoding is explicitly outside the document. The sizes and operation counts below come from that appendix. Its FORS occupancy column addresses a particular signing workload. It supplies no system-wide guarantee.
2. **Proof protocol.** The [existing flat prover](../../engine/src/flat/mod.rs#L20-L63) already uses F192 for challenge arithmetic and F64 for stored words. Changing the signature suite does not select the proof protocol or its security level. A proof-only change can keep the existing signature relation and its 48-byte keys. It leaves the signature assurance question separate.
3. **End-to-end assurance.** [Vitalik’s proposal](https://ethereum-magicians.org/t/why-160-bits-should-be-ethereums-long-term-security-level/30775) makes the case for planning upgrades together. The [BLAKE3 specification](https://c2sp.org/BLAKE3@v1.0.0) states a conditional general guarantee of at least 128 bits for outputs of at least 32 bytes. That statement alone cannot certify a 160-bit Crosslink system or quantify a quantum guarantee. Neither node width nor field width settles the question.

For **either** suite, retain the same intended obligations in [FlatGoals](../../formal/FlatGoals.lean). Require perfect completeness for valid witnesses, binding to the caller's statement and configuration, soundness, and knowledge of all selected signatures. Keep the strict extraction target, including copied proofs, unless a separately justified change wins approval. For each of the classical and quantum models independently, document the permitted resources, hash access, extraction semantics, failure probabilities and distribution error. Then connect those claims to signature authenticity, signing history, key-use limits and quorum authority. The 128 profile has a specified lifetime signing policy. Require an explicit policy for the wider suite. No numerical end-to-end claim has been established for either profile.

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

The [current binding](../../lean/src/blincs.rs#L57-L67) hashes the complete key with the vote identity as the BLAKE3 key. A 52-byte key also fits in a single block. The 712-call case assumes this convention survives. The proof can omit the raw signatures. No zero-knowledge property is claimed.

## Full proof measurements

**BLINCS-128 only.** Each fresh process proved a complete 1,024-signature vote. Two series each alternated heights 10 and 11 six times per allocator. All 48 outputs matched the [fixture hashes](../../engine/measurements/blake3/full.sha256) and passed a separate invocation of the current Rust verifier. The two sizes were 445,680 and 445,264 bytes respectively. The verifier uses the same Rust codebase. This provides repeatability evidence on two distinct votes, with no independent Lean verifier for the compact proof yet.

| Allocator | Runs | Median proving | Range | Median wall | Median separate verification | Max RSS | ≤2 s proving | ≤5 s proving |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Default | 24 | 1.652 s | 1.555–1.861 s | 1.675 s | 7.27 ms | 4.35 GiB | 24/24 | 24/24 |
| Bounded retention | 24 | 1.995 s | 1.873–2.283 s | 2.015 s | 8.02 ms | 4.17 GiB | 12/24 | 24/24 |

The default proving medians were 1.595 s in the [first series](flat.csv) and 1.743 s in the [repeat](repeat.csv). None reached 1.5 s. Both series ran the default settings first. Host variation and run order limit attribution to the allocator. Wall time includes the CLI's internal verification and file handling. The separate verification column measures the verifier itself in a second process.

## What the wider workload costs in isolation

[Six pairs](geometry.csv) used the existing [synthetic benchmark](../../engine/examples/whir_geometry.rs) with deterministic compression calls. Each process checks the BLAKE3 reduction equation and verifies the WHIR transcript using externally supplied call coordinates. The script compares both transcripts across runs of the same size. Measurements exclude generating synthetic rows, actual signature parsing, vote and quorum checks, and the complete wiring proof. The synthetic transcript sizes and verification times in the CSV apply only to WHIR.

| Calls | Groups | WHIR mu / lanes | Median commit | Median trace | Median opening | Median combined | Max RSS |
|---|---:|---:|---:|---:|---:|---:|---:|
| 574,464 | 9 | 27 / 54 | 0.442 s | 0.864 s | 0.438 s | 1.737 s | 4.15 GiB |
| 729,088 | 12 | 28 / 36 | 0.649 s | 1.080 s | 0.814 s | 2.548 s | 5.55 GiB |

The call count grew 26.9% and the combined median grew **46.7%**. Each column uses its own median. The [stack calculation](../../engine/src/flat/mod.rs#L55-L63) packs three strips per group of 65,536 calls. Moving from 27 to 36 strips crosses a power-of-two boundary. Opening time rose by about 0.38 s, the largest measured increase among the three stages. The experiment changes both workload and geometry, so it cannot isolate the cost of that boundary.

The initial default allocator probe completed the smaller case in 1.573 s. The larger one aborted on a 1,959,788,544-byte allocation under the 8 GiB virtual address limit. An address-space failure does not establish that the resident set exceeded 8 GiB. The paired results above use the same bounded retention settings for both workloads, alternate which runs first, and include all twelve successful runs. No production setting changed. **2.548 s is a component measurement. Full SLINCS-160 proving time, proof size, verification time and compliance with the 5 s and 8 GiB limits remain unknown.**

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

## Reproduction

The host reported Intel Core i7-13700HX, 16 available logical CPUs, x86-64 Linux and Rust 1.99.1. The engine used native release settings and the default inverse-rate logarithm of 1. The executable SHA-256 was `ce57b6cc301eaffdd530fd66ff6d76922a90bd00cb8ecef3ec9f988b6cb830d1`. Both scripts limit each benchmark process to 8 GiB of virtual address space, a Rust stack setting of 8 MiB and 16 Rayon threads. Bounded retention uses `_RJEM_MALLOC_CONF=retain:false,dirty_decay_ms:0,muzzy_decay_ms:0,narenas:4`.

Use the [fixture instructions](../observations/README.md) for the two signed batches and public files. Start in `pq-fat-pointer` with the pinned engine dependencies prepared and GNU time installed. Set `files` to the fixture directory and `replay` to an existing [full M2 replay](../register/README.md) directory. The geometry script builds two examples in a fresh scratch directory and prints its path. Only the four shape and call-count constants change in the larger example.

```bash
set -euo pipefail
(cd engine && cargo build --release --locked --offline)
cargo build --release --locked --offline --manifest-path statement/Cargo.toml --example witness_check
python3 -B verification/profiles/flat.py "$files" > "$files/flat-rerun.csv"
bash verification/profiles/geometry.sh
(cd verification && python3 -B -m profiles.scope "$replay" | cmp - profiles/scope.csv)
```

This study reads the existing replay and changes no Lean declarations, proof inputs, audit records or production sources.
