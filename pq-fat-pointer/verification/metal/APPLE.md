# Metal checks on Apple Silicon

**Hardware evidence, a model of the NTT kernels and a host simulation. No production file changed. Human review pending for every Lean statement here.** The [M7 plan](../METAL.md) and the [`chain` pilot](README.md) keep their scope and their open review queue, M7-01 through M7-07. This page indexes three additions made on a physical Mac against `dev` at `e4003a047` and states what each does and does not establish.

Machine: MacBook Pro `Mac16,6`, Apple M4 Max, 40 GPU cores, Metal 4, 128 GB, macOS 27.0 (26A428), native arm64, Xcode 16.2, Apple metal 32023.404, rustc 1.100.1, Lean 4.35.0. The shaders are the precompiled library that `engine/metal/build.rs` embeds.

| Folder | Kind of evidence | Result |
| --- | --- | --- |
| [hardware](hardware/README.md) | The real kernels on the real device against scalar references written from the definitions | No disagreement. Over 10,000 executed and matched cases per kernel, 2,830 of 2,830 injected one-bit corruptions caught ([mutate.txt](hardware/results/mutate.txt)), no diagnostics under Metal API validation or shader validation (each layer alone for the NTT family), 124 full proofs byte for byte the CPU proof with every run's trace showing the kernels dispatched |
| [ntt](ntt/README.md) | Lean proofs about a model of `ntt_pass1`, `ntt_pass2`, `ntt_pass3` and `ntt_transpose`, and index facts for `dense_rows` and the partial sums | Checked by stock Lean 4.35.0 and `leanchecker --fresh` with core Lean only. Axioms `propext`, `Classical.choice`, `Quot.sound`. Eight executable cases equal the Rust scalar reference |
| [dst](dst/README.md) | A seeded simulation of the host's dispatch, memory and failure handling as written, portable and GPU-free | 1,800,000 schedules. Two invariants fail for the host as written, on every path. Shrunk schedules are checked in |

## Per kernel

"Executed" means the public host function returned a result from the device and every compared word matched. Counts are from the plain run with seed 20261222 plus the one production-shape case each from `plain-large.tsv`; the validated runs are listed in the hardware readme.

| Kernel | Executed and matched | Host refused | Declined to the CPU | Mismatch | Lean model | Simulated host path |
| --- | ---: | ---: | ---: | ---: | --- | --- |
| `chain` | 10,033 | 267 | 0 | 0 | [pilot](README.md), one dispatch | `tree` |
| `ntt_transpose` | 10,800 | 1,313 | 388 | 0 | values, tile and coverage | `transpose` |
| `ntt_pass1` | 16,465 | 844 | 453 | 0 | values, grid, composition | `ntt` |
| `ntt_pass2` | 12,372 | 667 | 338 | 0 | values, grid, composition | `ntt` |
| `ntt_pass3` | 21,103 | 1,138 | 606 | 0 | values, grid, composition | `ntt` |
| `transpose` | 20,124 | 391 | 387 | 0 | none | `first_rounds`, `dense` |
| `histograms` | 10,094 | 207 | 200 | 0 | partial-sum indices only | `first_rounds` |
| `reduce_sums` | 10,094 | 207 | 200 | 0 | partial-sum indices only | `first_rounds` |
| `dense_rows` | 10,030 | 184 | 187 | 0 | indices only | `dense` |

`transpose` is observed only through its consumers, and `histograms` with `reduce_sums` only together. The references for the first rounds take their gate key words from `native-blake3/src/sumcheck/columns.rs`, so a shared misreading of that definition would not be caught; the sums and pairs are computed independently.

**Default proofs exercise one kernel.** At the default sixteen threads a 1,024-signature proof dispatches `chain` only, and an 8-signature proof dispatches nothing, because its buffers are below the registration threshold. The other eight kernels run at four threads or fewer, or when `CROSSLINK_GPU_NTT=1`, `CROSSLINK_GPU_PLANES` and `CROSSLINK_GPU_DENSE=1` ask. A passing default run is no evidence about them.

## Follow-up on host recovery

The [recovery change](dst/README.md#checked-recovery) addresses items 1–4
below. Its evidence comes from CPU tests, simulated failures, and a conditional
Lean proof. The physical Mac results above predate this change. Rerun the
hardware suite on the changed host before extending those claims. The
size checks and device memory limits in items 5–6 remain separate.

**Hardware rerun at `f4b2f0389`.** The fuzzer and 40 full-proof comparisons pass on the changed host, and 471 proofs with a Metal allocation, copy, registration or completion forced to fail on the device (321 at 256 signatures, 150 at 1,024) all came out byte for byte the CPU proof and verified. See [the archived hardware recovery report](https://github.com/ShieldedLabs/crosslink_monolith/blob/80c0f8cadb454818e7116d3bee6ab8ce32f998e0/pq-fat-pointer/verification/metal/hardware/README.md#the-recovered-host-and-forced-failures). An injected completion failure is a report of failure for a command that completed, so wrong data left by a failing GPU is still untested on hardware.

## Host findings at e4003a047

These were found by the simulation and by the proofs' hypotheses, confirmed by reading the source, and left as they are. None is a wrong accepted proof: `prove_with` verifies every flat proof before returning it, so corrupted GPU output gives a refused proof or a crash. That containment rests on the proof system's soundness, which nothing here establishes.

1. **No host function reads a command buffer's status.** `Tree::levels`, `encode_in_place`, `transpose_lane_major`, `first_rounds` and `dense_rows` wait for completion and then use or report the output. A failed command is reported as success and no fallback runs. [Shrunk schedules](dst/counterexamples/), for example `tree-as-written-I3.txt`.
2. **Buffer allocations are unchecked.** `metal` 0.33 returns the buffer without a nil check and no caller checks. [Schedules](dst/counterexamples/) ending in `I6`.
3. **Returning the CPU fallback after a failed NTT would not be enough by itself.** The in-place passes may already have overwritten block 0, which the fallback reads. A corrected host must refill block 0 or treat the failure as an error. This is about a hypothetical host and is recorded so the fix is not half made.
4. **A pipeline that fails to build after the availability probe panics.** `first_rounds_available` checks the device and the registrations, and the caller treats a later `None` as a bug.
5. **Unchecked size conditions.** `num_ntts << log_d < 2^32` and `rows < 2^32` are needed by the kernels' 32-bit indices and are not asserted by the host. They hold with wide margin at supported sizes, 2^22 rows of 56 words.
6. **`ntt_transpose` uses exactly this device's threadgroup memory limit,** 32,768 bytes. A device with a smaller limit fails to build that pipeline and every NTT entry point then declines to the CPU. With API and shader validation both on, the instrumented shader needs twice the memory and the pipeline is refused; either layer alone passes.

## What none of this covers

The correspondence between shader text and the Lean model is a human review boundary for the NTT model, pinned by a digest and line references, with no printer as `chain` has. Metal's compiler, driver, barrier and grid semantics are assumed. No other device, operating system or compiler ran. No concurrent calls into the Metal crate from several threads were made. No Metal error path was exercised on hardware. The merge prover was traced once on two 1,024-signer children: no Metal trace line at the default thread count, three lines with a pool of one thread (an availability probe for the first rounds and one `chain` leaf batch with its parent levels), and the same parent bytes both times. That is one observation, not coverage. Mixed CPU and GPU children are in the [archived recursive regression run](https://github.com/ShieldedLabs/crosslink_monolith/tree/80c0f8cadb454818e7116d3bee6ab8ce32f998e0/pq-fat-pointer/verification/recursion/apple).
