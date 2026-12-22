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

## Intel parent with direct signer storage and a split commitment

The [six comparisons](memory-candidates.csv) cover [256 fresh processes that produced proofs](memory-candidates-runs.csv). Each used the same pinned full inputs. The [executable hashes](memory-candidates-pins.csv) identify the binaries. The reference was built from [3b441953](https://github.com/ShieldedLabs/crosslink_monolith/tree/3b4419531333e4114e5671a3fd942c4bf13ef134/pq-fat-pointer) with the same compiler settings as the candidate. Both arms of the profile experiment used [the same four training pairs](../../verification/recursion/full/profile-pair.sh). We alternated both prover order and which verifier checked the candidate file first. The [checker](check_memory.py) recomputes the medians from the records, including the counts and order checks. No timed run was discarded.

Two changes operate at different points in the lifetime of the parent witness.

* The [transform](../../engine/intel-parent-lanes.patch) stores 48 lanes and one extra lane for a full tier-zero CPU commitment on Linux x86-64 with AVX2. The last lane gets its own transform in groups of eight. The other 48 share an ordinary pass. The 56-word row exists briefly in a tile for hashing or is reconstructed at each requested position. This removes seven resident zero words for each of 2,097,152 rows, exactly 112 MiB of backing storage. The hash input still contains all seven zeros in the original order. The [layout and grouped transform proofs](../../verification/recursion/full/FullSplit.lean) describe which indices must agree.
* [Signer rows](../../engine/src/flat/full/rows/emission.rs) use the template to write the first occurrence of a selected operand into its final array. Every occurrence still contributes to the computation. Each dot product writes terms in order, even when several products advance together. Each odd array duplicates its final coordinate. The [Lean model](../../verification/recursion/full/FullEmission.lean) covers this ordering and the low-bit conversion. Other platforms and unsupported templates retain the original gather. The extra lane optimization and direct storage are independent of the public proof format.

The first 16 pairs per comparison tested each change alone and the combination. Proving was 0.82% slower for the lane split alone and 0.59% slower for direct storage alone, by median paired change. The combination was 2.51% faster in the ordinary release and 2.64% faster in the profile build. We repeated the combined comparisons on the same executables with 32 new pairs each, reversing which comparison ran first.

| Confirmation medians | Ordinary reference | Ordinary combined | Profile reference | Profile combined |
| --- | ---: | ---: | ---: | ---: |
| Proving | 786.22 ms | 774.04 ms | 758.40 ms | 742.49 ms |
| Prover wall | 844.31 ms | 832.40 ms | 815.81 ms | 799.88 ms |
| Peak prover RSS | 2,146.4 MiB | 2,035.6 MiB | 2,143.4 MiB | 2,033.5 MiB |
| Verification | 221.22 ms | 217.06 ms | 145.17 ms | 139.23 ms |
| Verifier wall | 225.65 ms | 222.25 ms | 150.10 ms | 144.55 ms |
| Verifier RSS | 159.1 MiB | 159.8 MiB | 158.8 MiB | 159.1 MiB |

* In the confirmation runs, the median paired changes for proving, verification and peak prover RSS were −1.49%, −1.56% and −5.17% for ordinary builds. For profile builds the changes were −1.81%, −4.18% and −4.92%. The combined prover used less memory in every pair across both windows. The paired medians for verifier RSS increased slightly in confirmation, by 0.09% and 0.25%.
* The verifier algorithm is unchanged. On each candidate file we measured both executables as well. The median paired change comparing readers on that same file was +0.34% for the ordinary build and −1.59% for the profile build in confirmation. Variation in runtime and code placement can affect the result. There is no evidence here of an algorithmic improvement in verification.
* Pooling all 48 matched pairs per build, the large saving in time was at commitment. It was faster in 45 of 48 comparisons for each build, by a paired median 7.23% in the ordinary build and 6.88% with the profile. The profile build's overall median proving time was 742.02 ms. The combined profile prover beat its reference 38 times in 48. Across the 96 combined pairs, every candidate proof was exactly 309,580 bytes and the ordered statements added 476 bytes. Independent readers checked every result. These are fixed-input observations. No flat or Apple speed claim follows from the Intel parent changes.

### Published Intel parent medians

The [timing and memory row](intel-split.csv) and [stage row](intel-split-stages.csv) use all 48 profile runs of the combined implementation in [5c2a8e45](https://github.com/ShieldedLabs/crosslink_monolith/tree/5c2a8e456298aab42dcac219cc38a02c6e44c6b4/pq-fat-pointer). The build used the same measured code in both windows. The medians are 742.02 ms proving, 800.31 ms prover wall time, 140.14 ms verifying and 145.44 ms verifier wall time. Median peak RSS was 1.94 GiB for the prover and 159.3 MiB for the verifier. To calculate setup time, subtract all six stage durations from each trial total before taking the median. Rounding each process wall time to the nearest nanosecond removes decimal conversion noise. The checker above also verifies both CSV files. See the [separate run record](../2026-12-22-v5/README.md) for the Intel flat and Apple results.

## Earlier screens from this investigation

The [individual screens](memory-screen.csv) and [combined trials](memory-combinations.csv) include held candidates. Each table has [raw screen trials](memory-screen-runs.csv), [screen pins](memory-screen-pins.csv), [combined trials](memory-combinations-runs.csv) and [combined pins](memory-combinations-pins.csv). Rebuilding WOTS values, deferring signer rows and using an unpadded 49-lane Intel transform cost time. Two flat alternatives cut memory but lost on paired proving time in 24-pair repeats. Their changes of +2.65% and +0.28% led to keeping both out of the default path.

## Holding the current settings after 176 more paired trials

The [352 new observations](memory-reuse-runs.csv), [eight comparisons](memory-reuse.csv) and [digests and settings](memory-reuse-pins.csv) cover the full 2-to-1 Intel job. Every row verified, including the reference reader on each candidate file. Every file matched the 309,580-byte parent. The two public statements added 476 bytes. No setting below changes the published build.

### Reusing the first fold's input storage

In one instrumented run, filling the stack occupied 975 MiB of RSS. Commitment took this to 1,763 MiB, and the first arithmetic segment to 1,878 MiB. By the end of the second signer reduction it reached 2,017 MiB. The process reached 2,035 MiB by the opening, although only 40 MiB remained allocated then. The 392 MiB stack and 784 MiB initial codeword still had readers after commitment. The 96 MiB accumulator already served as scratch for hashing. A possible saving lay in both children’s signer arithmetic.

The [experimental changes](recycle-experiment.diff) kept the shared and translated operands contiguous. The first high fold frees 512 of the 1,024 extension buffers in each child. Their storage can hold one ordinary lift for each of 256 rows and four binary blocks for each of 64 rows. This avoids reserving about 77 MiB for the pair. The implementation keeps the order of terms, checks capacities before reuse and falls back for other shapes. The diff is for a disposable copy of the measured [engine](https://github.com/ShieldedLabs/crosslink_monolith/tree/5c2a8e456298aab42dcac219cc38a02c6e44c6b4/pq-fat-pointer/engine). Apply it from that engine with `patch --batch --fuzz=0 -p1`. The trial changed only `src/flat/full/rows.rs` and `src/flat/full/rows/emission.rs`. The two resulting SHA-256 digests are `66069f6ee479ea82e08fedbcad6e4e557317ad7844ba56f7dd536c6e3d16500a` and `3a7053faa20b9e8c4df2387bdce267e62dbd6ae80c54da078f9413264cc8d609`.

The ordinary build combines 16 original and 32 confirmation pairs. The profile-guided build combines two windows of 32 pairs each with the same training inputs. All times are medians in milliseconds. Each cell shows the reference followed by the candidate.

| Build | Prove | Prover wall | Verify | Verifier wall | Peak prover RSS in MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Release | 756.11 → 749.76 | 812.11 → 798.64 | 215.51 → 215.20 | 220.26 → 219.57 | 2,032.83 → 1,958.92 |
| Profile-guided | 733.66 → 737.10 | 789.22 → 786.60 | 138.45 → 139.65 | 143.74 → 144.36 | 2,035.61 → 1,959.11 |

Peak RSS fell in all 112 pairs. The profile-guided build won only 25 of 64 proving comparisons. Its median paired changes were −3.77% for peak RSS, +0.69% for proving time, +1.38% for arithmetic time and +1.60% for verification time. Comparing both readers on the same candidate file gave +0.13% for verification. The verifier algorithm stayed the same. The timing differences could reflect variance or code placement. With a requirement to preserve speed, these measurements do not justify adopting the change.

### Returning unused pages earlier

Four additional 16-pair tests compared identical copies of the profile-guided executable. Each changed only the candidate’s jemalloc `dirty_decay_ms`. This applied to its prover and its reader. The control reader retained its original settings for every file. Each percentage is a median of the 16 paired changes.

| Delay | Prover peak RSS | Prove | Verify |
| --- | ---: | ---: | ---: |
| 0 ms | −11.57% | +31.57% | +37.91% |
| 25 ms | −6.72% | +15.85% | +11.27% |
| 100 ms | −6.10% | +16.43% | +7.66% |
| 300 ms | −4.83% | +13.48% | +8.04% |

Every candidate reduced peak RSS and took longer to prove on every pair. We kept the existing allocator policy. The allocator trials used a local copy of the paired runner with separate control and candidate environments. To repeat them, copy the profile executable to a different path, pass the original as `--compare`, and vary the candidate setting only. For example, use `--new-conf retain:false,narenas:4,dirty_decay_ms:100` on Linux. The raw files record both environments and both executable hashes.

### Reusing contiguous rows across the two children

The first child expands 512 rows of field pairs while it reduces its signer table. The second child needs a similarly sized block. This [separate experiment](contiguous-experiment.diff) transfers the initialized vectors within one parent after the first reduction, checks their lengths and overwrites the entire live prefix with values from the second child. Other shapes retain the original path. The goal was to avoid touching up to 64.71 MiB of fresh suffix pages. The second interpolation can now write to a different region from the one it reads.

The [four windows](memory-bank.csv) contain [192 new processes that produced proofs](memory-bank-runs.csv), 24 matched pairs per window. The [binary and proof pins](memory-bank-pins.csv) match across the two repetitions of each compiler profile. Pooling both windows for that profile gives the following medians. All 192 parent proofs verified independently with the original reader and matched the same 309,580 bytes and 476 public bytes.

| Build | Prove ms | Wall ms | Verify ms | Verify wall ms | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary release | 755.07 → 752.26 | 811.92 → 804.26 | 216.60 → 215.06 | 221.96 → 220.16 | 2,037.34 → 1,989.60 |
| Profile-guided | 722.41 → 731.19 | 778.84 → 782.79 | 137.35 → 137.58 | 141.93 → 142.66 | 2,036.75 → 1,985.67 |

Peak RSS fell in all 96 pairs. In the ordinary release the paired median changes were −2.49% for peak RSS, −0.63% for proving time and −1.84% for verification time. With profile guidance the corresponding changes were −2.35%, +0.72% and −0.34%. Profile-guided arithmetic took 157.60 and 162.55 ms, a paired increase of 3.07%. The candidate won only 19 of 48 profile-guided proving comparisons. We kept the existing layout because the faster build failed the speed requirement.

For reproduction apply the diff with `patch --batch --fuzz=0 -p1` in a disposable copy of the [measured engine](https://github.com/ShieldedLabs/crosslink_monolith/tree/5c2a8e456298aab42dcac219cc38a02c6e44c6b4/pq-fat-pointer/engine). Confirm SHA-256 `9e6c6d4c393adce75feb24f853e3280b2592c1274a8fd0dacd1e2cd774bafbab` for `src/flat/full/proof.rs` and `80940c994621fe56fb70ab380287c5fb1f3fc75fa088d12085140b353b12f7ab` for `src/flat/full/rows.rs`. Use the same [four training pairs](../../verification/recursion/full/profile-pair.sh) for both profile-guided builds. The checker recomputes the pooled statistics independently from the trial rows.

### Reserving the full parent’s staging buffers

The [candidate](parent-reserve.diff) reserves the top builder’s vectors using public workload estimates, sizes the top sumcheck scratch once and avoids rewriting the already-zero gap on the checked staged path. The two compiler profiles used the same 12 workers, 8 GiB address-space limit and allocator settings as the previous trial. Both profile-guided builds used the same four training pairs.

The [four windows](memory-reserve.csv) comprise 96 matched pairs. The [trial rows](memory-reserve-runs.csv) and [binary and proof pins](memory-reserve-pins.csv) cover all 192 fresh proving processes. The original reader independently verified every parent. All proofs matched the same 309,580 bytes and used 476 bytes of public input. The following medians pool the 48 pairs for each compiler profile.

| Build | Prove ms | Prove wall ms | Verify ms | Verify wall ms | Peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ordinary release | 757.11 → 728.01 | 812.11 → 781.42 | 216.91 → 215.73 | 222.01 → 220.25 | 2,036.44 → 1,976.59 |
| Profile-guided | 746.22 → 720.51 | 805.48 → 775.26 | 142.50 → 140.31 | 147.26 → 145.35 | 2,035.71 → 1,976.94 |

Ordinary release recorded paired median changes of -4.29% for proving, -0.17% for verification and -2.81% for peak RSS. The candidate proved faster in 41 of 48 pairs. Profile-guided recorded paired median changes of -3.57% for proving, -0.50% for verification and -2.89% for peak RSS. The candidate proved faster in 38 of 48 pairs.

The candidate’s verification median increased in the repeat window for each build, by 0.52 ms for ordinary release and 2.22 ms for profile-guided release. These comparisons used the performance checkpoint, and the combined verifier revision still needs its own matched trial before adoption. The default prover keeps its existing allocation path.

Apply the diff in the engine at [the pinned performance checkpoint](https://github.com/ShieldedLabs/crosslink_monolith/tree/e4003a0474a064d54452417f7e736788880b5ca5/pq-fat-pointer/engine) with `patch --batch --fuzz=0 -p1`. The [benchmark driver](../../verification/recursion/full/bench.py) alternates the two executables and verifies each output independently. Recompute the summary with `python3 -B check_memory.py`.
