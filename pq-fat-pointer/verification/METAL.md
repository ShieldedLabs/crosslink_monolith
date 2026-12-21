# M7 · Apple Metal correspondence

**Planned. Flat proving only. Recursion excluded.** No kernel or dispatch proof is complete. Start with the BLAKE3 path once its exact portable reference and buffer interface are fixed. The work can proceed one primitive at a time while the independent verifier remains the priority.

## Intended claim

For each supported input and configuration, prove that every permitted schedule of the Metal implementation returns the same live output words as the reference computation, respects the memory contract and preserves unrelated state. A CPU fallback must produce the reference result from intact inputs. An explicit error must prevent use of partial output. Account separately for progress and resource assumptions. For a deterministic prover, equality at the transcript boundary must ultimately give identical proof bytes.

An entry in this plan is a proof target. Each target needs a named Lean statement, human review, a source fingerprint and a replay record before it can contribute to the implementation claim. Keep the scope of a source theorem separate from assumptions about compiled code and the execution platform.

## Source inventory

The starting snapshot is [b089a90d](https://github.com/ShieldedLabs/crosslink_monolith/tree/b089a90da1460c7cc79fee0ce71496e9e374621e/pq-fat-pointer/engine/metal). It contains nine Metal entry points. Refresh this list against the release under review, including generated variants and host callers.

| Kernel | Reference result to prove | Host obligations |
| --- | --- | --- |
| [`chain`](../engine/metal/src/blake3.metal) | The specified keyed BLAKE3 chaining values and root words for each supported leaf and parent, including prefix state, block flags, word order and the final block | [Tree code](../engine/metal/src/lib.rs) and [leanVM integration](../engine/gpu-merkle.patch) supply the intended chaining value, blocks, row ranges, offsets, tree order and retained levels |
| [`ntt_transpose`](../engine/metal/src/ntt.metal) | The scalar message layout with the same lane order and zero padding | [NTT dispatch](../engine/metal/src/ntt.rs) checks dimensions, offsets and alignment for each buffer |
| [`ntt_pass1`, `ntt_pass2`, `ntt_pass3`](../engine/metal/src/ntt.metal) | One, two or three layers of the specified additive transform over the binary field | Prove the in-place schedule, twiddle generation, initial copy, remaining layers and supported shapes compose to the same complete codeword |
| [`transpose`](../engine/metal/src/sumcheck.metal) | The scalar layout of the active bit planes with exact padding and stride | [Sumcheck dispatch](../engine/metal/src/sumcheck.rs) and the [caller](../native-blake3/src/sumcheck.rs) use the correct active count, strides, offsets and split |
| [`histograms`, `reduce_sums`](../engine/metal/src/sumcheck.metal) | The complete weighted field sums for every requested round, including partial groups and tails | Prove CPU and GPU contributions partition the work, use the same weights and combine in the prescribed order |
| [`dense_rows`](../engine/metal/src/sumcheck.metal) | Every requested dense row matches scalar evaluation, including inactive lanes | Prove the table encodings, round selection and handoff to the next sumcheck phase |

## Proof sequence

1. **Freeze the contracts.** State the mathematical operations and layouts independently in Lean. Specify supported sizes, endianness, integer widths, wrapping operations, aliasing and initialization. Give the portable scalar code and the accelerator the same contract.
2. **Connect the shader source.** Model the Metal subset actually used, including fixed-width arithmetic, grid indexing, address spaces, barriers and atomics where applicable. Link the model to source through a checked translation or generated source with a proved correspondence. An independently written Lean model by itself covers only that model. Prove bounds, complete output coverage and freedom from conflicting accesses for all allowed schedules.
3. **Connect the host.** Extract the portable Rust planning and combination logic through Charon and Aeneas where supported. Give each unsafe or foreign call an explicit contract. Cover buffer registration, copied and shared buffers, lifetimes through completion, offsets, sizes, access modes, command ordering, completion status and release. Track each unverified bridge separately.
4. **Compose every branch.** Account for architecture and device checks, thread counts, runtime overrides, partial offload, unavailable kernels and error paths. Prove when fallback can safely reuse the original input or must reconstruct it. Prove that the caller consumes only a fully completed result. Compose each primitive with the exact transcript and proof interface used by the flat prover.
5. **Record the trust boundary.** Pin the [build script](../engine/metal/build.rs), shader sources, macro expansion, Rust features, target, compiler flags and toolchain. Distinguish precompiled libraries from runtime compilation. Record any remaining compiler, driver, framework, memory-model and hardware assumptions. Recheck proofs from source with the official Lean kernel independently of Leap caches.

## Evidence to keep separate

* **Formal results** identify the exact declarations, source coverage, assumptions and unsupported paths. Track the host and each kernel separately.
* **Apple hardware tests** require evidence that each intended kernel actually ran. Compare intermediate buffers, transcript bytes and verified proofs with the scalar reference. Exercise copied and registered memory, allowed boundary sizes, partial groups and several CPU/GPU splits. A Metal device probe establishes availability only. Leaf and parent traces cover Merkle execution only.
* **CPU fallback tests** exercise disabled GPU use, missing devices and recoverable failures. A skipped test or CPU-only pass gives no evidence of shader execution.
* **Performance** uses separate reproducible runs with the target hardware, memory accounting and dispatch path recorded. Timing and byte agreement are empirical evidence.
