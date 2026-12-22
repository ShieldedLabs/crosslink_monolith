# M3 evidence · 2026-12-21

**Scope** — Flat BLINCS-128 only. The mathematical design is a candidate. All timings below are measurements of the Rust v3 payload. The v4 tests use a Rust fixture driver isolated from the production engine and the Lean specification. There are no v4 performance claims.

## What was checked

| Check | Coverage | Result |
| --- | --- | --- |
| Leap development | Lean 4.35.0 and Leap 4.35-0.10, offline | Final source elaborated. No final-source compatibility issue observed. |
| Stock Lean | Clean project directory, pinned Lean 4.35.0, no local project oleans copied, Lake artifact cache disabled | [530 declarations](declarations.txt) in FlatProtocol passed the transitive axiom audit. Only propext, Classical.choice and Quot.sound allowed. The official [fresh kernel replay](replay.txt) completed with exit code 0. |
| Rust | Eight portable admission tests and 26 engine library tests | Passed. Existing x86 build warnings concern unused ARM helpers. |
| Application agreement | 45 raw votes, 12 roster comparisons, 28 decoded small witnesses | Lean and Rust agreed on 5 accepts and 40 rejects. Three rosters matched and nine were rejected. The disclosed plan agreed with direct verification on the 28 decoded witnesses. |
| Envelope and transcript | [Eight v4 proofs](cases.txt) at 1, 2, 3, 8, 32, 256, 1,024 and 1,024 signers | Rust and Lean agreed on the domain digest and first challenge. All eight transcripts, including nonce checks and authenticated rows, replayed. Each of the 12 header bytes was changed separately. These changes, truncation and appended bytes were rejected. |
| Cross-version checks | Each v3 proof compared with a newly generated v4 proof on the same input | The roster, hints and first root matched. Rust and Lean rejected all eight v3 payloads under the v4 domain. Rust also rejected all eight v4 payloads under v3. |
| Domain checks | Three substitutions per proof, with the payload and parser input held fixed | The [test driver](fixtures/vectors.rs) changed version, suite and profile **only in the domain**. All 24 changes altered the first challenge and caused the arithmetic verifier to reject. This exercises binding separately from parsing. |
| Arithmetic | One, two and three signers | The Lean mathematical equations consumed every event. Recomputed hints matched the disclosed calls. Changed vote and damaged opening tests rejected. |

The [v4 checksums](v4.sha256) cover each complete frame and the 56-byte conformance vector consisting of the 32-byte domain digest followed by the first challenge as three little-endian u64 limbs. The latter tests the seed after absorbing the first commitment. The frame length includes its 12-byte header.

| Roster size | Selected positions | v4 frame bytes | First challenge in wire order |
| ---: | --- | ---: | --- |
| 1 | 0 | 170,272 | `6095e55981e3b4efbc7006fd233043c41c40d3ae237b9ea9` |
| 1,024 | 3, 17, 900 | 235,452 | `60d6f6a3e5185a3d6bcf377cb00099d0822b4f812b54600d` |
| 1,024 | All, height 10 | 446,684 | `ca4070bbc11e150a15f89f0e02b9d752a89d1f0e8235d247` |
| 1,024 | All, height 11 | 447,100 | `898c6a32ab94ee5a9a1f5852766130a2f957c7d1d5dc7491` |

The sparse case assigns 681 units to each of the three signers and one to each of the other 1,021 members. Signed stake is 2,043 out of 3,064. Three times the signed stake is 6,129 and twice the total is 6,128. The 1,683 calls span a partial final group. Recomputing the hints from the signed batch checks ordering across the gaps.

Both full proofs had 814 transcript events. Above three signers the Lean cases stop after transcript and path authentication. The Rust driver checked the full arithmetic on all eight cases. The dense Lean generator was typechecked. We did not attempt to run its exhaustive enumeration. Testing leaves independent implementation, full correspondence, extraction, soundness and perfect completeness open.

## Measuring the existing engine

This x86-64 Linux host reported an Intel Core i7-13700HX and 16 available logical CPUs. Rust 1.99.1, locked release build, 16 Rayon threads and an 8 MiB Rust stack setting were used. Each benchmark process had an 8 GiB virtual-address-space limit. The input pairs were [the pinned 1,024-signature votes](../../engine/measurements/blake3/full.sha256) at heights 10 and 11. Each proof was checked in a separate Rust process and matched the archived digest. The certificates occupy 445,680 and 445,264 bytes. These v3 measurements exclude the new envelope. Regenerating the proofs in the v4 domain changes which paths are opened, so adding 12 bytes to the old sizes would give the wrong answer.

The [benchmark driver](../profiles/flat.py) alternates the heights for six pairs per allocator setting. It runs the default allocator settings first and then a second set with explicit jemalloc retention controls. Proving time comes from the engine. Wall time includes process startup and local verification. The verification column uses the separate verifier's internal timer. Peak RSS is the maximum measured for any prover process. These are fixture measurements on a shared host.

| Build | Allocator | Median prove | Median wall | Median verify | Peak RSS | Prove ≤ 5 s |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| baseline | default | 1.6962 s | 1.725 s | 6.815 ms | 4.349 GiB | 12/12 |
| baseline | bounded | 2.0399 s | 2.060 s | 7.545 ms | 4.171 GiB | 12/12 |
| current | default | 1.5145 s | 1.545 s | 7.264 ms | 4.345 GiB | 12/12 |
| current | bounded | 1.7673 s | 1.785 s | 6.970 ms | 4.167 GiB | 12/12 |

[Baseline](baseline.csv) used commit `70f699fe` and executable SHA-256 `374f3f136ca0ad8aa5e88149c31e5fe65baef1697c8a51968d371ff8a3f64be9`. The [newer engine](current.csv) at `44558659` produced SHA-256 `573143f7b2f1d204cd51fc45e13ddc0d6c176d9651f4ffddf0209f33433a5925`. The [engine source manifest](engine.sha256) covers the newer setup script, patches, lockfile and relevant source files. The underlying leanVM checkout is `029b584a0d74aa62dd1868b7aabda2a5ed406f16` with the local patch stack applied.

All seven proofs were regenerated on the newer engine and matched byte for byte. During [this separate agreement run](concurrent.txt) other work was active on the host. The two full proofs took 5.4263 s and 4.0885 s. The former exceeded the 5 s ceiling. These concurrent samples are reported separately from the 12-run groups. A median below the target gives no worst-case timing guarantee. The preferred goal remains 1.5 s, with 2 s acceptable and 5 s a hard ceiling under the agreed target conditions.

## Reproduction

Use the [M2 prerequisites](../README.md#reproduce-the-combined-check), local Lean dependency packages, the [patched upstream engine](../../engine/setup.sh) and a populated Cargo cache. The development invocation needs Leap on PATH. The official invocation needs a new absolute path and uses the pinned stock toolchain. From `pq-fat-pointer/verification` run

```bash
run=$(mktemp -d)
bash protocol/check.sh --leap
bash protocol/check.sh "$run/official"
cd ..
python3 -B verification/profiles/flat.py "$run/official" > "$run/measurements.csv"
```

[check.sh](check.sh) starts with [source fingerprints](source.sha256). It copies the project sources into a fresh build directory, shares dependency packages only, clears inherited Lean paths, compiles with the stock tools, compares the audited declarations and invokes `leanchecker --fresh -v ProtocolAudit`. The latter replays the environment from an empty kernel environment, including imported constants. Leap artifacts are outside this path. It then runs the application tests and [eight protocol fixtures](fixtures/check.sh). The [fixture build](fixtures/build.sh) imports the test driver into a disposable copy of the native engine and compiles a separate binary. It leaves the production engine and its default v3 domain intact. The checks compare [the small fixture hashes](small.sha256), the pinned full-size hashes, the v4 vectors and the expected Lean case log.

The [case driver](ProtocolCases.lean) is test code. It uses a disclosed batch for small-case comparisons. The mathematical [checks](FlatProtocol.lean#L829-L835) predicate receives only the statement and the decoded body. Its existential roster must match the literal bytes, commitment and admission conditions. The [audit driver](ProtocolAudit.lean) checks definitions and theorems, including helpers. The scripts, native compilation and physical hardware remain outside the kernel result.
