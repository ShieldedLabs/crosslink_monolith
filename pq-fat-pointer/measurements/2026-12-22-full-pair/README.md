# Full 2-to-1 recursion · 22 December 2026

We measured [the experimental full parent](../../verification/recursion/full/README.md) on Intel and Apple hardware. A relay starts with two independently signed and proved v5 votes at heights 10 and 11. Each has 1,024 signers. The timer includes verifying the two flat proofs at the relay and producing the parent. Signing and flat proof generation are outside that interval. The recipient sees a 309,580-byte `CLBFULL6` parent, two ordered public statements totalling 476 bytes and an expected profile. It receives no child data.

| Device | Trials | Proving | Prover wall | Verification | Verifier wall | Prover peak RSS | Verifier peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Intel Core i7-13700HX laptop | 16 | 0.889 s | 0.957 s | 261.3 ms | 265.9 ms | 2.29 GiB | 174.7 MiB |
| Apple M4 Pro (CircleCI) | 6 | 0.646 s | 0.669 s | 135.3 ms | 140.9 ms | 2.65 GiB | 178.1 MiB |

Each figure is a median over all trials for that build. We started separate processes for proving and verification. The wall clock includes startup, file access and exit. Verification ran separately after the prover exited. The measurements cover the two fixed inputs. They establish neither a worst-case bound nor end-to-end security.

## Intel Core i7-13700HX

We measured [24879f17](https://github.com/ShieldedLabs/crosslink_monolith/tree/24879f178e3715bc2e83bcb0f31be4945ccb8b8e/pq-fat-pointer/engine/src/flat/full) against [184dd9df](https://github.com/ShieldedLabs/crosslink_monolith/tree/184dd9dfebb46f5fd2ed82f1bfc02074212888bc/pq-fat-pointer/engine/src/flat/full). The prover keeps both groups of signer assignments in the committed stack as it constructs the witness. Workers reuse scratch space and the completed circuit determines the final layout. The timing includes both child checks. The median verification time uses the candidate’s own recipient. This session used Linux 6.18.64 under KVM with 16 virtual CPUs, Rust 1.99.1 and the native CPU target. Both binaries used the default [release profile](../../engine/Cargo.toml) with fat LTO and one code generation unit. The process limit was 8 GiB of address space, with twelve threads, memory tier 0, CPU proving and `_RJEM_MALLOC_CONF=retain:false,narenas:4`. No project compilation or Lean replay ran during this session.

The 16 pairs alternated reference-first and candidate-first. The candidate won 14 pairs, with a median per-pair reduction of 5.17%. All 16 candidate proofs finished in under one second. Every proof matched the pinned digest. The reference verifier accepted each candidate, and the candidate verifier also checked each in a separate process. Each rejected the reversed order. See [Intel medians](intel.csv) and [stage medians](intel-stages.csv). Stage medians need not sum to the median total.

* Candidate executable SHA-256 `51562a8f02e367e82052112375908b2ff2b3da106bdd4ef8739856ad5d874505`.
* Reference executable SHA-256 `cb515fa7aaf712efdfa1ee8515f8933dd32cf4083ea1af2960dc3894d89649ef`.

## Apple M4 Pro

[Job 24](https://circleci.com/circleci/1e22611b-827f-4f40-a45d-ae5be3bf4a4d/96955b96-5dd8-4f5e-a54e-31fba0afae1e/24) measured [184dd9df](https://github.com/ShieldedLabs/crosslink_monolith/tree/184dd9dfebb46f5fd2ed82f1bfc02074212888bc/pq-fat-pointer/engine/src/flat/full). The runner reported `Apple M4 Pro (Virtual)`, six virtual CPUs, 28 GiB of RAM, macOS 26.3 and Rust 1.100.1. We used the Xcode 26.4.1 image, fat LTO, one code generation unit, the Apple M1 target, six threads, memory tier 0 and `CROSSLINK_NO_GPU=1`. We checked peak RSS against 8 GiB for each process. macOS used its normal address space and reported no swap use before or after the trials.

The runner tested seven configurations, reversing their order in alternate rounds. The candidate beat [22b25751](https://github.com/ShieldedLabs/crosslink_monolith/tree/22b257516a07430ce7adf8f6df4b31740eff9f85/pq-fat-pointer/engine/src/flat/full) in all six pairs. The median paired reduction in proving time was 28.87%. Most of the improvement also applied with SME disabled. In a separate comparison within the same job, enabling SME on the same candidate binary reduced proving time by a median 1.39% across six pairs. Dispatch tracing confirmed SME on BLAKE3 and both signer diagonals and NEON on both signer folds. The published verification time uses the candidate verifier.

Each of the 42 parents had the exact [pinned digest](../../verification/recursion/full/parents.sha256). A separate reference process verified every parent. A second process checked the candidate outputs with their own verifier. The reversal checks rejected swapped statements. The downloaded parents also verified on Intel. All 42 full circuit tests passed, and the small, mixed and two full-size parent vectors agreed byte for byte between the M4 and Intel.

* [Apple medians](apple.csv). The full circuit source tree ID is `08db2840df2b5a656959ccc72dd278008ea788d4`.
* Temporary benchmark snapshot `18179a6900c926c5c6d59e611bcfe741867e6bc5` carried the changes as a patch against the reference. Candidate executable SHA-256 `a3b32efd5a4033e1747084945b71552be11793b98d77592566d86539b179f2ef`.
* This manual job used 848 CircleCI credits.

## Intel memory experiments

### Direct placement of signer rows

The [16 matched pairs in the main table](intel-staging.csv) compare `24879f17` with `184dd9df`. Median peak prover RSS fell from 2,661 to 2,347 MiB. Every pair used less memory and took fewer minor page faults. The median paired changes were −11.88% for peak RSS, −5.17% for proving time and −1.86% for standalone verification time. The verifier’s own peak RSS rose by 0.64 MiB. Every parent was exactly 309,580 bytes.

The [allocation profile](intel-stack-profile.csv) comes from a separate six-pair diagnostic session. The two groups of 1,024 rows each contain 19,564 eight-byte words per row. Keeping both copies until the 392 MiB stack is built costs 305.69 MiB of payload plus allocator overhead. The new prover places each finished row in that stack and reuses the worker’s temporary row. Live allocation after constructing the stack fell from 1,487 to 1,175 MiB. By commitment both builds held about 2,074 MiB live. The original allocation still affected RSS because jemalloc kept freed pages mapped. The largest sampled live allocation in each build was about 2,176 MiB just before the first signer reduction. Larger short-lived allocations between samples are possible.

We enabled jemalloc statistics on both diagnostic builds, refreshed the allocator epoch at each checkpoint and read the process status from `/proc/self/status`. The CSV lists medians in KiB for live allocation, active pages, jemalloc’s resident and retained estimates, kernel RSS, peak RSS so far and virtual size. These builds used eight code generation units and no LTO. Every diagnostic proof matched the pin and passed a separate verification. Release timings and peak RSS above come from the uninstrumented binaries.

### Compact signer rows

We ran a separate [16-pair comparison](intel-memory.csv) with the same Intel build settings, CPU configuration and inputs as above. The comparisons below use only this session. Compact storage for signer rows in `184dd9df` reduced median peak prover RSS from 2,762 to 2,657 MiB against `402e4fca`. Memory use fell in every pair. The median of paired percentage changes was −3.95% for peak RSS, −2.83% for proving time and −0.82% for verification time. The prover won 11 pairs on time. All 32 proofs matched the 309,580-byte parent pin and passed independent verification. These observations describe this workload and host.

The candidate executable SHA-256 was `cb515fa7aaf712efdfa1ee8515f8933dd32cf4083ea1af2960dc3894d89649ef`. The reference executable SHA-256 was `5aeeeea8b9222485689fb97a870ff70151a3686ad31cdaa3a9ff163e4ab50a18`.

## Reproduction

Build the reference and candidate in separate clean checkouts using `bash setup.sh` and `cargo build --locked --release --example full_pair` under `pq-fat-pointer/engine`. Use the [v5 native fixture generator](../../verification/compact/v5/cases/native.sh) to prepare the input directory. For Intel, use `--runs 16 --threads 12` in the command below. The [benchmark](../../verification/recursion/full/bench.py) accepts an optional reference executable for a two-build comparison.

```bash
python3 -B verification/recursion/full/bench.py /absolute/candidate/full_pair \
    /absolute/v5-fixtures /absolute/new-output --compare /absolute/reference/full_pair \
    --runs 6 --threads 6 --tier 0
```
