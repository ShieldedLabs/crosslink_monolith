# M3 evidence · 2026-12-20

**Scope** — Flat BLINCS-128 only. The mathematical design is a candidate. All timings below are measurements of the Rust v3 payload. The new header exists only in the proposed Lean format.

## What was checked

| Check | Coverage | Result |
| --- | --- | --- |
| Leap development | Lean 4.35.0 and Leap 4.35-0.10, offline | Final source elaborated. A development run with an invalid Fin helper triggered compiler diagnostics and a panic. Replacing it with a checked index constructor resolved the failure. No final-source compatibility issue observed. |
| Stock Lean | Clean project directory, pinned Lean 4.35.0, no local project oleans copied, Lake artifact cache disabled | [421 declarations](declarations.txt) in FlatProtocol passed the transitive axiom audit. Only propext, Classical.choice and Quot.sound allowed. The official [fresh kernel replay](replay.txt) completed with exit code 0. |
| Rust | Eight portable admission tests and 26 engine library tests | Passed. Existing x86 build warnings concern unused ARM helpers. |
| Application agreement | 45 raw votes, 12 roster comparisons, 28 decoded small witnesses | Lean and Rust agreed on 5 accepts and 40 rejects. Three rosters matched and nine were rejected. The disclosed plan agreed with direct verification on the 28 decoded witnesses. |
| Envelope and transcript | [Seven Rust proofs](cases.txt) at 1, 2, 8, 32, 256, 1,024 and 1,024 signers | Frame round trip and corrupted metadata, length, truncation and trailing byte cases passed. All Fiat–Shamir schedules, nonce checks and Merkle openings replayed. |
| Arithmetic | One and two signers | The mathematical equations consumed every event. Recomputed hints matched the disclosed calls. Changed vote and damaged opening tests rejected. |

Both full proofs had 814 transcript events. The 1,024-signer cases stop after transcript and path authentication in Lean. The full arithmetic on these cases was checked by Rust. No independent implementation, end-to-end equivalence, extraction theorem, numerical soundness claim or perfect completeness result follows from these checks. The dense mathematical generator was typechecked, with no attempt to run its exhaustive enumeration.

## Measuring the existing engine

This x86-64 Linux host reported an Intel Core i7-13700HX and 16 available logical CPUs. Rust 1.99.1, locked release build, 16 Rayon threads and an 8 MiB Rust stack setting were used. Each benchmark process had an 8 GiB virtual-address-space limit. The input pairs were [the pinned 1,024-signature votes](../../engine/measurements/blake3/full.sha256) at heights 10 and 11. Each proof was checked in a separate Rust process and matched the archived digest. The certificates occupy 445,680 and 445,264 bytes. The proposed frame would occupy 445,692 and 445,276 bytes respectively.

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

[check.sh](check.sh) starts with [source fingerprints](source.sha256). It copies the project sources into a fresh build directory, shares dependency packages only, clears inherited Lean paths, compiles with the stock tools, compares the audited declarations and invokes `leanchecker --fresh -v ProtocolAudit`. The latter replays the environment from an empty kernel environment, including imported constants. Leap artifacts are outside this path. It then runs the application tests and the seven protocol fixtures. It checks [the small fixture hashes](small.sha256), the pinned full-size hashes and the expected Lean case log.

The [case driver](ProtocolCases.lean) is test code. It uses a disclosed batch for small-case comparisons. The mathematical [checks](FlatProtocol.lean#L785-L790) predicate receives only the statement and the decoded body. Its existential roster must match the literal bytes, commitment and admission conditions. The [audit driver](ProtocolAudit.lean) checks definitions and theorems, including helpers. The scripts, native compilation and physical hardware remain outside the kernel result.
