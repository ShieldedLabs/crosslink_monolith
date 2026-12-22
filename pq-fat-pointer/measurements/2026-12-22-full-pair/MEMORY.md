# Intel allocation and timing experiments

The workload is a complete parent proof of two 1,024-signer v5 certificates. Each process receives the same two ordered statements, the same child bytes and the same configuration. The independent recipient needs the parent and 476 public bytes. The pinned parent is 309,580 bytes with SHA-256 `a07005baa40d25ec5ecf381af875f6e2f229e341ae0988c10f8303438a00a72c`. A separate flat workload starts with 1,024 actual BLINCS-128 signatures and must reproduce the 448,380-byte [v5 proof](../../verification/compact/v5/cases/certificates.sha256) for `h10`.

## Method

* Intel Core i7-13700HX, Linux x86-64, Rust 1.99.1, native CPU, fat LTO and one code generation unit for both builds. Twelve Rayon and prover threads, GPU off, tier zero, jemalloc `retain:false,narenas:4`, hard 8 GiB virtual address limit per process.
* Run [bench.py](../../verification/recursion/full/bench.py) for the parent or [flat_memory.py](flat_memory.py) for the flat workload. Each pair alternates which build goes first. The two builds use identical files. Each process starts from scratch. Heavy local compiles and formal replays were kept out of the timing windows.
* Verify every result in a new process and check the exact proof digest and public bytes. For the candidate also run the reference verifier. Compare the verification time of each build's own reader. Test reversed statements or a wrong vote in the first pair. A digest mismatch or unexpected decision stops the run.
* Report medians over every trial. For the paired statistic, compute 100 × (candidate / reference − 1) in each pair, then take the median. A negative value means a reduction. Counts of lower values omit ties. Elapsed measured computation and process wall time are separate totals. The latter includes process startup, I/O and teardown. RSS is the process high-water mark reported by `wait4`.

## Final confirmation

The [last matched trials](memory-final.csv) used one integrated source tree for both workloads. The [exact measurements](memory-final-runs.csv) and [digests](memory-final-pins.csv) include a separate control for the flat storage change. The recursive comparison uses [39b96caf](https://github.com/ShieldedLabs/crosslink_monolith/commit/39b96caf54085bf804880be02c475b44af049808) as its reference. For the other two comparisons, the reference contains all combined changes except the transposed storage changes in [engine.rs](../../native-blake3/src/engine.rs), [sumcheck.rs](../../native-blake3/src/sumcheck.rs), [columns.rs](../../native-blake3/src/sumcheck/columns.rs) and [projected.rs](../../native-blake3/src/sumcheck/projected.rs). These rows are separate trials with their own controls.

| Workload and control | Pairs | Prove ms | Wall ms | Verify ms | Verify wall ms | Peak MiB | Proof bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Two v5 children, reference commit | 24 | 829.6 → 772.0 | 897.5 → 827.7 | 231.7 → 213.9 | 236.5 → 218.3 | 2,342.9 → 2,145.1 | 309,580 |
| Two v5 children, flat change alone | 24 | 766.4 → 763.4 | 822.9 → 818.0 | 216.7 → 215.2 | 221.7 → 220.1 | 2,146.5 → 2,145.2 | 309,580 |
| One v5 proof, flat change alone | 32 | 1,573.7 → 1,569.2 | 1,654.5 → 1,647.8 | 8.84 → 8.64 | 10.61 → 10.21 | 4,378.6 → 3,707.5 | 448,380 |

The full build won all 24 pairs on parent proving time and peak memory. It won 23 on verification. The median within-pair reductions were 6.93%, 8.38% and 7.74% respectively. Median verifier memory stayed near 159 MiB. The two final workload comparisons saved memory on all 56 pairs. For the flat change alone, the median paired reduction in flat memory was 15.15%. All 32 flat proofs took less than five seconds. Timing was effectively stable, with 21 wins for proving and 19 for verification. The parent never takes the transposed flat path. Changes below 1% there are too small to attribute to that code.

An [earlier confirmation](memory-integration.csv) measured the fast recursive code and the flat change independently. See [paired runs](memory-integration-runs.csv), [pins](memory-integration-pins.csv) and [recursive phase data](intel-full-stages.csv) for that window. The extra contraction experiment in the same table did not justify changing the default. Performance numbers here apply to this host, compiler and workload. They are measurements of an experimental implementation.

## Reproduction

Run `python3 -B measurements/2026-12-22-full-pair/check_memory.py` from `pq-fat-pointer` to recompute all paired medians and win counts from the retained observations. It also checks the table’s proof digests against the fixture pins. The original runners checked the actual proof bytes.

Run the commands below in `pq-fat-pointer` with two isolated release build directories. Each build uses the same Rust toolchain and the engine's native settings. Set `cases` to the output from [the fixture generator](../../verification/compact/v5/cases/native.sh), including the witnesses. The bench directory must be new. The checkers stop on any digest mismatch, reader disagreement or memory cap violation.

```bash
(cd engine && bash setup.sh && cargo build --locked --release --example full_pair --example compact_v5)
export _RJEM_MALLOC_CONF=retain:false,narenas:4
python3 -B verification/recursion/full/bench.py "$candidate/full_pair" "$cases" "$out/pair" \
  --compare "$reference/full_pair" --threads 12 --tier 0 --runs 24
python3 -B measurements/2026-12-22-full-pair/flat_memory.py "$candidate/compact_v5" \
  "$fast_without_flat/compact_v5" "$cases" "$out/flat" --threads 12 --runs 32 --reference-first
```

The original flat run always invoked the independent reference reader first. The `--reference-first` switch reproduces this. Omit the switch for new measurements to alternate which verifier runs first as well as which prover runs first.

For the diagnostic builds, use a disposable copy of the prepared engine and its upstream directory. Place an empty `.scratch-profile` in that engine and run `python3 -B measurements/2026-12-22-full-pair/instrument.py "$scratch/engine"` once. Compile with `CARGO_PROFILE_RELEASE_LTO=false` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8`. Collect the `mem,` lines on stderr. Take the medians per phase and compare against [the allocation table](intel-lifetimes.csv).

## Isolating the memory changes

This [24-pair experiment](memory-ablation.csv) used the [digest-reader checkpoint](https://github.com/ShieldedLabs/crosslink_monolith/commit/8088a1f080b0077333147ef68dbd67723f49824f). Each comparison is a separate timing window, so use its own control.

| Control | Prove, control → combined | Peak RSS, control → combined | Verify, control → combined | Pairs with less RSS |
| --- | ---: | ---: | ---: | ---: |
| Digest checkpoint | 817.35 → 752.33 ms | 2,342.7 → 2,148.4 MiB | 220.7 → 210.4 ms | 24/24 |
| Speed changes only | 791.28 → 755.43 ms | 2,332.3 → 2,144.5 MiB | 216.1 → 213.1 ms | 24/24 |
| Memory changes only | 775.18 → 760.17 ms | 2,161.1 → 2,148.0 MiB | 216.2 → 213.9 ms | 19/24 |

Adding the memory work to the speed build reduced median paired RSS by 8.10%. Paired proving time fell 4.08% with 19 wins. Verification fell 1.22% with 17 wins. These measurements support adopting the combined change under this workload. They do not guarantee a speedup for every invocation. See [individual measurements](memory-ablation-runs.csv) and [executable and proof digests](memory-ablation-pins.csv).

## What stays live

The [allocation snapshots](intel-lifetimes.csv) came from separate instrumented builds. They refresh jemalloc statistics and read Linux `/proc/self/status` at phase boundaries. Each cell is the median of six new processes. Every result reproduced the pinned bytes and verified independently. These builds used the release profile without LTO and with eight code generation units to collect diagnostics. Their timings are excluded from the comparisons.

* Both children need their own witness and equation order. Within one child, repeated operands share a stored value. Where all the real rows have one common offset plus a bit, the first difference can be computed from bits. The terminal calculation still reads the complete committed coordinates. Before finalizing the stack the combined build had 1,025 MiB allocated, down from 1,174 MiB. The same 149 MiB difference persisted through commitment.
* The commitment stays live until the opening. The Linux CPU path lends the as-yet unused field accumulator to the BLAKE3 reduction. Its prefix is cleared before accumulation begins. The scratch copy would otherwise occupy about 77 MiB across 472 planes. The code checks capacity before sampling and uses a separate store on other paths.
* Freed data may remain resident in jemalloc's cache. After the opening only about 40 MiB remained allocated, yet median process high-water RSS reached 2,145 MiB in the combined profile. Allocation snapshots locate the overlap. Only the uninstrumented runs decide whether to ship a change.

* The flat job formerly held both inputs of each of 10,752 carry gates. The new storage holds 11,904 transposed 64-bit words per 64 calls. The four early rounds use worker-local scratch. Later rounds recover both needed operands from XOR differences of the transposed words, with a zero suffix where a fold needs padding. At 8,976 groups this saves 657.42 MiB of backing storage. The allocation trace shows that reduction from workspace reservation through the hash stage. The process total also includes allocator and worker activity.
* The flat dispatch requires x86-64 AVX2 and GFNI, the ordinary memory tier and exactly 574,464 active calls. Other shapes, other targets and reduced-memory modes use their existing paths. The two-children workload has only 30,194 active hash calls. The guard test and the direct dense transcript comparison run in [the full check](../../verification/recursion/full/check.sh).

## Follow-up experiments

The [summary](memory-next.csv), [192 individual observations](memory-next-runs.csv) and [executable and proof digests](memory-next-pins.csv) cover four experiments with 24 pairs each. For each comparison the first build alternated, and each candidate output passed an independent verifier.

* The compiler profile trained on four other ordered pairs cut parent proving time by a median 2.61% per pair and verification by 35.97%. It reused the same statement pool, so the result measures a specific workload.
* Separating 48 lanes from the last lane saved 110 MiB in median peak RSS. It increased median paired proving time by 0.46% and verification by 0.43%. This form stays experimental.
* Using the private transcript buffer translated with Charon and Aeneas had negligible impact on peak memory. In the parent run the median paired changes were +0.88% in proving and +0.10% in verification. Median flat proving times were 1.609 s and 1.612 s. This work improves correspondence coverage. We claim no memory or speed benefit from it.

## Earlier screens from this investigation

The [individual screens](memory-screen.csv) and [combined trials](memory-combinations.csv) include held candidates. Each table has [raw screen trials](memory-screen-runs.csv), [screen pins](memory-screen-pins.csv), [combined trials](memory-combinations-runs.csv) and [combined pins](memory-combinations-pins.csv). Rebuilding WOTS values, deferring signer rows and using an unpadded 49-lane Intel transform cost time. Two flat alternatives cut memory but lost on paired proving time in 24-pair repeats. Their changes of +2.65% and +0.28% led to keeping both out of the default path.
