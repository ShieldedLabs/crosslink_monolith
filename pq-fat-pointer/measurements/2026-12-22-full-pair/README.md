# Full 2-to-1 recursion · 22 December 2026

We measured [the experimental full parent](../../verification/recursion/full/README.md) at [22b25751](https://github.com/ShieldedLabs/crosslink_monolith/tree/22b257516a07430ce7adf8f6df4b31740eff9f85/pq-fat-pointer/engine/src/flat/full). A relay starts with two independently signed and proved v5 votes at heights 10 and 11. Each has 1,024 signers. The timer includes verifying the two flat proofs at the relay and producing the parent. Signing and flat proof generation are outside that interval. The recipient sees a 309,580-byte `CLBFULL6` parent, two ordered public statements totalling 476 bytes and an expected profile. It receives no child data.

| Device | Trials | Proving | Prover wall | Verification | Verifier wall | Prover peak RSS | Verifier peak RSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Apple M4 Pro (CircleCI) | 8 | 0.904 s | 0.944 s | 143.8 ms | 149.5 ms | 3.52 GiB | 198.5 MiB |

Each figure is a median over all trials for that build. We started separate processes for proving and verification. The wall clock includes startup, file access and exit. Verification ran separately after the prover exited. The measurements cover the two fixed inputs. They establish neither a worst-case bound nor end-to-end security.

## Apple M4 Pro

[Job 23](https://circleci.com/circleci/1e22611b-827f-4f40-a45d-ae5be3bf4a4d/96955b96-5dd8-4f5e-a54e-31fba0afae1e/23) reported `Apple M4 Pro (Virtual)`, six virtual CPUs, 28 GiB of RAM, macOS 26.3 and Rust 1.100.1. The runner used the Xcode 26.4.1 image. The release build used fat LTO, one code generation unit and the Apple M1 target for PMULL. We used six threads, memory tier 0 and `CROSSLINK_NO_GPU=1`. We checked every process's measured peak RSS against 8 GiB. macOS used its normal address space. The runner reported no swap use before or after the trials.

The reference was [d19b2080](https://github.com/ShieldedLabs/crosslink_monolith/tree/d19b2080a46dd8a8c2065e58a17ac8170c500d15/pq-fat-pointer/engine/src/flat/full). The same runner built the reference and four candidates. We reversed the entire execution order on alternate trials. The final build proved faster in all eight pairs. The median of each pair’s percentage reduction was 6.23%. The individual optimizations interact. This result applies to the combined implementation.

Each parent had the exact [pinned digest](../../verification/recursion/full/parents.sha256). A separate reference process checked every parent, including the reference outputs. A second process checked candidate outputs using the corresponding candidate verifier. Both rejected reversed statements. Intel independently verified the downloaded winning parent. All 24 full circuit tests passed, including the comparison with the eight [v5 fixture pairs](../../verification/compact/v5/cases/certificates.sha256) of statements and proofs. The small, mixed and two full-size parent vectors agreed byte for byte between the M4 and Intel.

* [Apple medians](apple.csv). The source tree ID for the full circuit is `8b367a4666d556e92722150e6c18141e4652b19f`.
* Temporary benchmark snapshot `317227e17ea0ebe8b8b6401e662d413f24d8426b` carried the circuit changes as a patch against the reference. The temporary branch was removed after collecting the results. The candidate executable SHA-256 was `77ad034aff0c187c3b70337c198a6f573736ee38201545145b11d3335d7bed1a`.
* Four manual CPU jobs tested memory settings, arithmetic, parallelism and the combined implementation. Jobs 20 through 23 used 1,872 CircleCI credits in total. The table reports the final job's candidate trials only.

## Reproduction

Build the reference and candidate in separate clean checkouts using `bash setup.sh` and `cargo build --locked --release --example full_pair` under `pq-fat-pointer/engine`. Use the [v5 native fixture generator](../../verification/compact/v5/cases/native.sh) to prepare the input directory. The [benchmark](../../verification/recursion/full/bench.py) accepts an optional reference executable for a two-build comparison.

```bash
python3 -B verification/recursion/full/bench.py /absolute/candidate/full_pair \
    /absolute/v5-fixtures /absolute/new-output --compare /absolute/reference/full_pair \
    --runs 8 --threads 6 --tier 0
```
