# Full 2-to-1 recursion · 22 December 2026

We measured [the experimental full parent](../../verification/recursion/full/README.md) on Intel and Apple hardware. A relay starts with two independently signed and proved v5 votes at heights 10 and 11. Each has 1,024 signers. The timer includes verifying the two flat proofs at the relay and producing the parent. Signing and flat proof generation are outside that interval. The recipient sees a 309,580-byte `CLBFULL6` parent, two ordered public statements totalling 476 bytes and an expected profile. It receives no child data.

| Device | Trials | Proving | Prover wall | Verification | Verifier wall | Prover peak RSS | Verifier peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Intel Core i7-13700HX laptop | 16 | 0.890 s | 0.959 s | 235.6 ms | 240.3 ms | 2.29 GiB | 159.0 MiB |
| Apple M4 Pro (CircleCI) | 10 | 0.570 s | 0.594 s | 126.0 ms | 131.2 ms | 2.20 GiB | 160.2 MiB |

Each figure is a median over all trials for that build. We started separate processes for proving and verification. The wall clock includes startup, file access and exit. Verification ran separately after the prover exited. The measurements cover the two fixed inputs. They establish neither a worst-case bound nor end-to-end security.

## Intel Core i7-13700HX

We measured [a6f91bd8](https://github.com/ShieldedLabs/crosslink_monolith/tree/a6f91bd8c3217259e5e4ed95e1319fa5fb3110c9/pq-fat-pointer/engine/src/flat/full) against [24879f17](https://github.com/ShieldedLabs/crosslink_monolith/tree/24879f178e3715bc2e83bcb0f31be4945ccb8b8e/pq-fat-pointer/engine/src/flat/full). Two workers checked one v5 certificate each. The updated code stores selector points and uses separate low and high factors in the transpose of top-level gates. Signer dot products retained their dense selector table. Candidate and reference verifiers ran in separate processes. The table uses the candidate’s verifier. We added one rejection test after timing. Production sources were identical. This session used Linux 6.18.64 under KVM with 16 virtual CPUs, Rust 1.99.1 and the native CPU target. Both binaries used the default [release profile](../../engine/Cargo.toml) with fat LTO and one code generation unit. The process limit was 8 GiB of address space, with twelve threads, memory tier 0, CPU proving and `_RJEM_MALLOC_CONF=retain:false,narenas:4`. No project compilation or Lean replay ran during this session.

The 16 pairs alternated reference-first and candidate-first. The candidate won 13 pairs, with a median per-pair reduction of 5.70%. All 16 candidate proofs finished in under one second. Every proof matched the pinned digest. The reference verifier accepted each candidate, and the candidate verifier also checked each in a separate process. Each rejected the reversed order. See [Intel medians](intel.csv) and [stage medians](intel-stages.csv). Stage medians need not sum to the median total.

* Candidate executable SHA-256 `4b61732443a18308d29cd2a4ac12a04c70b4add78bbc40e1800e1360b62d895a`.
* Reference executable SHA-256 `51562a8f02e367e82052112375908b2ff2b3da106bdd4ef8739856ad5d874505`.

## Apple M4 Pro

[Job 27](https://circleci.com/circleci/1e22611b-827f-4f40-a45d-ae5be3bf4a4d/96955b96-5dd8-4f5e-a54e-31fba0afae1e/27) measured [ea974eb0](https://github.com/ShieldedLabs/crosslink_monolith/tree/ea974eb0baf141517dd3846c09a8d7998f9049cc/pq-fat-pointer/engine) against [184dd9df](https://github.com/ShieldedLabs/crosslink_monolith/tree/184dd9dfebb46f5fd2ed82f1bfc02074212888bc/pq-fat-pointer/engine). The runner reported `Apple M4 Pro (Virtual)`, six virtual CPUs, 28 GiB of RAM, macOS 26.3 and Rust 1.100.1. We used the Xcode 26.4.1 image, fat LTO, one code generation unit, the Apple M1 target, six threads, memory tier 0 and `CROSSLINK_NO_GPU=1`. We checked peak RSS against 8 GiB for each process. macOS used its normal address space and reported no swap use before or after the trials.

We tested nine configurations on the same machine and reversed the order in alternate rounds. The candidate used the two independent relay workers, direct assignment, factored verifier weights and [Apple CPU transforms](../../engine/apple-whir.patch). It kept the 49 live words per row and supplied the omitted zeros at the hash boundary. It also finished and hashed the extension in smaller groups. The intermediate `accum` build used the new relay and selector weights with direct assignment and the earlier transforms.

The candidate was faster in all ten pairs, with median paired reductions of 11.85% in proving time, 8.08% in verification time and 17.06% in peak prover RSS. The standalone verifier used 10.05% less memory. All ten trials improved on both times and both memory measurements. We also alternated which verifier ran first on the same candidate proof. The table reports the candidate verifier's time. See the [device medians](apple.csv), [stage medians](apple-stages.csv) and [paired results](apple-paired.csv).

The first trial traced SME on BLAKE3 and both signer diagonals and NEON on both signer folds. A separate, unshipped variant grouped the butterflies and batched leaf padding. Enabling SME on that same binary reduced proving time by a median 1.05% in ten pairs, winning eight. The rest of the gain cannot be attributed to SME alone. We excluded the extra grouping, padding and buffer-recycling changes from the release.

All 90 proofs matched the [pinned digest](../../verification/recursion/full/parents.sha256). A separate reference process checked every proof and each candidate ran its own verifier. The reversal controls rejected swapped statements. The downloaded parents matched byte for byte and also verified on three Intel builds. The most inclusive configuration ran 45 full circuit tests, nine PCS tests, one mixed-product test and all three pinned parent cases. The measured configuration ran the two full-size inputs. The release also has a test-only case checking either child failing the relay screen.

* Job source `b03a2ff162f9c87e162d1c870d1d3bb5c69f0df4` carried the patches in a disposable fork branch. The measured configuration was `cosets`.
* Candidate executable SHA-256 `c4b0ca8e02c5ef837111aa524a94d570413945bc0aa9e13ab55bf96727bd3d24`.
* Reference executable SHA-256 `a3b32efd5a4033e1747084945b71552be11793b98d77592566d86539b179f2ef`.
* This manual job used 1,244 CircleCI credits.

## Intel memory experiments

### Smaller selector tables

In [16 matched pairs](intel-selectors.csv), the candidate verifier used 159.0 MiB versus 173.6 MiB. Every pair verified faster and used less verifier memory. The median paired reductions were 11.84% in verification time and 8.09% in verifier peak RSS. The prover changed little in memory terms, using 2,344 versus 2,350 MiB. The median arithmetic stage took 244.6 ms versus 275.9 ms. The paired session is the basis for these comparisons. Absolute medians vary between sessions.

### Direct placement of signer rows

The [16 direct-placement pairs](intel-staging.csv) compare `24879f17` with `184dd9df`. Median peak prover RSS fell from 2,661 to 2,347 MiB. Every pair used less memory and took fewer minor page faults. The median paired changes were −11.88% for peak RSS, −5.17% for proving time and −1.86% for standalone verification time. The verifier’s own peak RSS rose by 0.64 MiB. Every parent was exactly 309,580 bytes.

The [allocation profile](intel-stack-profile.csv) comes from a separate six-pair diagnostic session. The two groups of 1,024 rows each contain 19,564 eight-byte words per row. Keeping both copies until the 392 MiB stack is built costs 305.69 MiB of payload plus allocator overhead. The new prover places each finished row in that stack and reuses the worker’s temporary row. Live allocation after constructing the stack fell from 1,487 to 1,175 MiB. By commitment both builds held about 2,074 MiB live. The original allocation still affected RSS because jemalloc kept freed pages mapped. The largest sampled live allocation in each build was about 2,176 MiB just before the first signer reduction. Larger short-lived allocations between samples are possible.

We enabled jemalloc statistics on both diagnostic builds, refreshed the allocator epoch at each checkpoint and read the process status from `/proc/self/status`. The CSV lists medians in KiB for live allocation, active pages, jemalloc’s resident and retained estimates, kernel RSS, peak RSS so far and virtual size. These builds used eight code generation units and no LTO. Every diagnostic proof matched the pin and passed a separate verification. Release timings and peak RSS above come from the uninstrumented binaries.

### Compact signer rows

We ran a separate [16-pair comparison](intel-memory.csv) with the same Intel build settings, CPU configuration and inputs as above. The comparisons below use only this session. Compact storage for signer rows in `184dd9df` reduced median peak prover RSS from 2,762 to 2,657 MiB against `402e4fca`. Memory use fell in every pair. The median of paired percentage changes was −3.95% for peak RSS, −2.83% for proving time and −0.82% for verification time. The prover won 11 pairs on time. All 32 proofs matched the 309,580-byte parent pin and passed independent verification. These observations describe this workload and host.

The candidate executable SHA-256 was `cb515fa7aaf712efdfa1ee8515f8933dd32cf4083ea1af2960dc3894d89649ef`. The reference executable SHA-256 was `5aeeeea8b9222485689fb97a870ff70151a3686ad31cdaa3a9ff163e4ab50a18`.

## Flat v5 memory experiment

We tried assigning signatures a small group at a time and expanding the link selectors only when needed. We excluded this candidate. In 20 fresh pairs against `24879f17`, the median prover peak fell from 4,368 to 4,330 MiB. All 20 pairs used less prover memory. Proving took 1.695 s in each build to three decimals, with 10 candidate wins. Verification medians were 8.35 ms for the reference and 8.31 ms for the candidate. The median within-pair change was a 0.82% increase in verification time, so we could not establish a win with no slowdown. Each proof matched the 448,380-byte v5 fixture and passed independent verification. This comparison used the Intel build settings above and one 1,024-signer witness. It is separate from the published flat v3 benchmark.

## Reproduction

Build the reference and candidate in separate clean checkouts using `bash setup.sh` and `cargo build --locked --release --example full_pair` under `pq-fat-pointer/engine`. Use the [v5 native fixture generator](../../verification/compact/v5/cases/native.sh) to prepare the input directory. For Intel, use `--runs 16 --threads 12` in the command below. The [benchmark](../../verification/recursion/full/bench.py) accepts an optional reference executable for a two-build comparison.

```bash
python3 -B verification/recursion/full/bench.py /absolute/candidate/full_pair \
    /absolute/v5-fixtures /absolute/new-output --compare /absolute/reference/full_pair \
    --runs 6 --threads 6 --tier 0
```

## Next Apple CPU experiments

The [offline Apple comparison](apple-whole/README.md) prepares a compact 49-lane control and a split 48+1 candidate. A separate mode compares 128-row and 256-row tiles on the split path. Use the profile-guided mode to compare trained executables against each other. This package records actual dispatch, checks all ordered outputs and keeps instrumented binaries out of the timed runs.

Neither change is enabled in the engine. The portable checks exercised both widths and retention modes on Linux. The driver and parser tests include synthetic records. No M4 measurement of these two changes is available yet. The [20-run confirmation](../2026-12-22-v5/README.md#apple) remains the measured result.
