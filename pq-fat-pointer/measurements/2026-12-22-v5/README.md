# BLINCS-128 flat and full recursive proofs · 22 December 2026

We measured the experimental [verifier and prover](https://github.com/ShieldedLabs/crosslink_monolith/tree/3b4419531333e4114e5671a3fd942c4bf13ef134/pq-fat-pointer) at `3b441953`. Each row reports medians across all measured trials of that configuration. Proving and verification use separate processes. The wall times include process startup, file handling and exit. Each peak is the median of process high-water marks.

| Hardware | Workload | Trials | Proving | Prover wall | Verification | Verifier wall | Prover peak | Verifier peak |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Intel Core i7-13700HX | Flat | 32 | 1.579 s | 1.661 s | 8.39 ms | 9.89 ms | 3.62 GiB | 28.1 MiB |
| Apple M4 Pro (CircleCI) | Flat | 20 | 1.251 s | 1.333 s | 5.92 ms | 9.64 ms | 4.24 GiB | 12.9 MiB |
| Intel Core i7-13700HX | Parent | 24 | 0.732 s | 0.789 s | 137.98 ms | 142.82 ms | 2.09 GiB | 158.9 MiB |
| Apple M4 Pro (CircleCI) | Parent | 20 | 0.515 s | 0.543 s | 88.27 ms | 93.70 ms | 1.98 GiB | 160.4 MiB |

* The flat proof covers 1,024 actual BLINCS-128 signatures for the height-10 vote. The proof is **448,380 bytes** plus a 238-byte public statement. The timer starts after decoding the batch. The process also verifies the proof, checks the witness and writes both files. On Intel 32 of 32 finished proving in under five seconds. On Apple 20 of 20 did so.
* The parent takes the two already-proved height-10 and height-11 votes in order. Both have 1,024 signers. The timed relay checks both children, creates the witness and proves their complete verification. The recipient needs the two ordered statements, the expected configuration and a **309,580-byte parent**. The statements add 476 bytes. On Intel 24 of 24 parents took under a second to prove. These experiments use fixed inputs and cannot establish a worst-case bound.
* Every proof matched the pinned [flat](../../verification/compact/v5/cases/certificates.sha256) or [parent](../../verification/recursion/full/parents.sha256) digest. A separate reference process checked every candidate output. Each candidate also ran its own verifier independently. A mismatched vote or reversed parent statement order had to fail in the initial controls. The two architectures produced identical bytes. These tests do not establish cryptographic soundness or formal correspondence with native code.

## Reading the evidence

[Individual trials](trials.csv) preserve every arm and round in the two comparisons on each host. Each round reversed the previous order. The candidate verification columns use the same build as its prover. The extra control verification columns record an independent reference process on those same bytes. The reference itself uses one separate verifier process. Its control columns are empty. Timed runs exclude fixture preparation, signing, compilation, training and network transport.

Run `python3 -B check_runs.py` in this directory to check the counts, order, build consistency, proof digests, sizes, memory limits, and [paired comparisons](paired.csv). It recomputes the [flat](flat.csv), [Intel](intel.csv) and [Apple](apple.csv) summaries from the trial records. The original runners checked the proof bytes. This script validates the retained records. For the flat residual, subtract the four directly measured stages from each trial before computing the median. The [Intel stages](intel-stages.csv) and [Apple stages](apple-stages.csv) show the six parent stages. Their medians need not add up to the median total.

## Intel

On Linux under KVM with 16 virtual CPUs we used Rust 1.99.1, native instructions, tier zero and 12 workers. An 8 GiB address-space limit applied to the entire proof and verification processes. No Lean or compiler workloads were scheduled during the timed comparisons. The prover's CPU pressure counters measure the whole host.

* For the parent, `base` is the ordinary release build of the same source. `learned` uses [profile-guided compilation](../../verification/recursion/full/profile-pair.sh). We observed median paired changes of -2.93% for proving, -34.75% for verification and +0.03% for prover peak RSS.
* For the flat job `release` is the current ordinary release build. `base` is the retained pre-projection executable from the [flat memory experiment](../2026-12-22-full-pair/memory-final-pins.csv). We observed median paired changes of -1.43% for proving, -2.42% for verification and -15.06% for prover peak RSS. The [allocation study](../2026-12-22-full-pair/MEMORY.md) traces both parent and flat peak lifetimes separately.

## Apple

[CircleCI job 37](https://circleci.com/circleci/1e22611b-827f-4f40-a45d-ae5be3bf4a4d/96955b96-5dd8-4f5e-a54e-31fba0afae1e/37) used a virtual Apple M4 Pro with six CPUs and 28 GiB on macOS 26.3. We built with Rust 1.100.1 and the Apple M1 compiler target. The runtime probe and trace confirmed SME2, streaming SVE and the four-row NEON fallback. GPU dispatch was disabled. The runner checked measured RSS against 8 GiB after each process. macOS had no enforced virtual memory cap. The job used 2,184 CircleCI credits. The temporary test branch has been removed.

* All nine parent arms ran 20 times on the same runner. The measured configuration `learned` has median paired changes of -2.29% for proving, -52.09% for verification and -9.47% for prover peak RSS relative to [the prior release](https://github.com/ShieldedLabs/crosslink_monolith/tree/8eddbd1428b4cc66d33e076c822fd1c510de60dc/pq-fat-pointer). Every pair used less memory. Verification times were particularly sensitive to the allocator and build configuration. The single-arena comparison in the paired table keeps both builds on the same alternative allocator setting.
* The 515.206 ms confirmation median did not repeat the earlier 496.423 ms result from a different runner and source snapshot. Treat the 500 ms target as outstanding. The 20 timed Apple flat pairs showed median paired changes of -0.89% for proving, +0.33% for verification and +0.00% for prover peak RSS. Verifying the same candidate file with both readers in alternating order gave a median paired change of −0.41%. We claim no reduction in flat verification time or flat memory on Apple.
* `buffer` adds only the extracted transcript buffer to the control. `memory` also borrows the accumulator during BLAKE3 and shares signer operands. `combined` adds NEON for complete four-row batches left after streaming. `learned` applies the compiler profile to the same source. A suffix of `_one` requests one jemalloc arena. `combined_nosme` disables SME while allowing NEON. The build flags, default allocator, thread count and hardware are shared within each primary comparison.
* CircleCI checked all 58 full-parent tests and the three pinned pairs. The nine downloaded sample parents were byte-identical and the shared bytes passed three Intel verifier builds with reversed-order rejection. The flat sample matched the Intel fixture byte for byte and verified on Intel.

## Reproduction

Use [the fixture generator](../../verification/compact/v5/cases/native.sh) to create `cases`, including the full witness. Work in `pq-fat-pointer` with the compiler for the relevant architecture, the matching `llvm-tools-preview`, and separate reference and candidate build directories. The parent compiler training uses duplicates, a reversed pair and a sparse pair. The measured ordered pair is held out, but the individual statements also occur during training.

```bash
(cd engine && bash setup.sh && cargo build --locked --release --example full_pair && cargo build --locked --release --example compact_v5)
ref="$PWD/engine/target/release/examples/full_pair"
bash verification/recursion/full/profile-pair.sh "$out/trained" "$cases" "$ref"
export _RJEM_MALLOC_CONF=retain:false,narenas:4
python3 -B verification/recursion/full/bench.py "$out/trained/full_pair" "$cases" "$out/parent" \
  --threads 12 --tier 0 --runs 24 --compare "$ref"
python3 -B measurements/2026-12-22-full-pair/flat_memory.py \
  "$PWD/engine/target/release/examples/compact_v5" "$reference_flat" "$cases" "$out/flat" \
  --threads 12 --runs 32
```

On Apple use six threads and 20 runs, unset the allocator override and compare against the prior release. To reproduce the full experiment, run the nine named arms in the order recorded for trial 1, reverse that order on every other trial, and alternate which process verifies the candidate file first. All builds use `CROSSLINK_NO_GPU=1`. The hardware labels and times refer only to these runs.

* Intel profile digest `e4d9c33f9d29827f01e3635197509f958174f47bc7c2a986a8cb172259d05f85`.
* Apple profile digest `64ff47a1062dcbebb2d9d3aa063c3f2a3dc44f1124f21bf6dd40e8b2b0cc615c`.
* Temporary Apple job revision `b3659cc8256e63e2dde7799b2374b94290099ed1`. Its [source pins](apple-source.sha256) can be checked with `sha256sum -c` at the repository root of the measured release. The executable digests are recorded in every trial.
