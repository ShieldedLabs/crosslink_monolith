# Full 2-to-1 recursion, experimental

A relay can now prove two complete verifications of [compact v5](../../compact/v5/README.md) children. The recipient uses one parent certificate, two ordered 238-byte public statements and the independently expected profile. The relay never needs raw signatures. This is an unaudited prototype. No zero-knowledge guarantee is intended. Keep the [partial WHIR merge](../README.md) and its benchmarks separate.

## Inputs and restrictions

* The only experimental profile here is `CLBFULL6` followed by bytes `05 01 01 02` for child version, suite, log inverse rate and arity. This test encoding can change. A flat proof or earlier merge cannot be passed in its place. The entire parent fits a 1 MiB decoder limit. The body has no length field. The two proof cursors must meet exactly.
* The profile determines the parent IV and prefixes the ordered hash input. Each public statement is used verbatim, including its signer bitmap. There is no variable-length concatenation. The caller pins the expected chain vote and roster per child. Use `verify_for` with independent expected contexts and the per-vote bitmap policy, or supply trusted statements directly. Duplicate votes are allowed and confer no additional weight.
* The relay verifies the two complete framed inputs, then uses normalized private openings inside the circuit. The claim is that some bounded standalone proof exists for each exact public statement. There is no public commitment to a particular encoding of either private proof. See [the checked Lean relation](../../compact/v5/FullPair.lean).
* Each roster and hint list is constrained inside the parent. Different signer counts and stack dimensions are supported. The parent cannot be used as a child here. The design for an arbitrary number of votes is [bookmarked separately](../../compact/v5/FULL.md#deferred-design-bookmark).

## Implementation map

The [source](../../../engine/src/flat/full/) shares the same program for proving and verification. In verification mode no child inputs are available. Public statement fields determine the schedule. Advice may determine private values only.

1. [Admission](../../../engine/src/flat/full/roster.rs) checks each 48-byte key, nonzero u64 weight and 32-byte finalizer name. Two seats may share a key. Distinct names admit a separating polynomial evaluation because a pair of unequal degree-three polynomials excludes at most three points. Equal names cannot pass for any choice. Large rosters use a permutation of the projections with strict unsigned order. Public zero padding is removed with exact multiplicity, even when one real projection is zero. Bit addition checks the strict threshold by testing whether twice the unselected stake is smaller than the selected stake. The roster root and the entire unaligned input [hash](../../../engine/src/flat/full/hash.rs) use the original bytes. The [word alignment reduction](../../../engine/src/flat/full/align.rs) checks the low 16-bit windows at a fresh point. A random binary-linear map binds all 64 source slices to the original words. The high 48 bits follow by linear division. This replaces explicit bit gates with another proof obligation.
2. [Transcript](../../../engine/src/flat/full/transcript.rs) checks each digest, scalar observation and nonce with standard BLAKE3, including the XOF continuation. Grinding consumes the same draw used for the first positions. The schedule bounds the full child length even with one unshared path per occurrence.
3. [Child equations](../../../engine/src/flat/full/equations.rs) enforce the original gate sumcheck, packing, ring switch and mixed opening. Forward evaluation of the linear compression circuit uses the product of word challenges on the IV term. The original standalone code transposes that same circuit.
4. [Signature wiring](../../../engine/src/flat/full/signature.rs) enforces the same 561 calls per signature, fixed destinations, variable path directions and copied words. [WOTS](../../../engine/src/flat/full/wots.rs) ranks subsets in the opposite direction to the standalone decoder. Each integer rank is below 2^58, where powers of the chosen generator are injective. The eight counter bits are checked in four pairs of 89-bit streams. These are exact encodings. They introduce no computational hardness assumption.
5. [Merkle checks](../../../engine/src/flat/full/merkle.rs) sort by a network of Boolean switches with range checks on the retained positions and an explicit nondecreasing-order check. Equal positions use identical rows. All occurrences of a shared parent agree on both inputs. The inverse network restores the query order before [WHIR](../../../engine/src/flat/full/whir.rs) applies its coefficients and every final equality.
6. [The parent proof](../../../engine/src/flat/full/proof.rs) binds the BLAKE3 rows and arithmetic witness under one WHIR commitment. The low digest aliases the packed row. The high output is constrained at the same call reduction point. Each child's [signer block](../../../engine/src/flat/full/rows.rs) folds the signer axis of a shared multiplication circuit before reducing its gates. Each row has independent assignments. The wired ports, statement-specific constants, and sum of all signer contributions remain constrained in the top circuit. [Position tables](../../../engine/src/flat/full/factors.rs) separate the low ten bits of each call index from the remaining bits. The predecessor table accounts for borrowing across that boundary. An extra product sumcheck binds their weighted use to the child challenges in the top circuit. A sum of products uses one selector for that equation, shared by all its terms. Aligned power-of-two bands cover the occupied columns. A two-lane sumcheck covers the first strip of packed rows and the arithmetic tail. No arithmetic gate addresses the other strips. Each unused arithmetic weight is zero, so signer bands can occupy that space. Their values still participate in any covering point evaluation. One mixed opening checks each band, both linear evaluations, the ring claim over the full packed region and the out-of-domain claim. A value computed solely by the relay is insufficient.

## Prover work sharing

The prover allocates one aligned buffer for the complete commitment. Workers write disjoint ranges for the packed rows, arithmetic words and signer bands, including zeros for gaps, partial blocks and inactive lanes. The WHIR opening takes ownership of that same buffer. A supported Apple CPU can compute part of the lane evaluations earlier. The verifier remains independent of that scheduling choice.

The relay checks the two compact v5 proofs on separate workers. Each worker runs the same standalone verification used in `compact::check_children` before parsing that child's advice. The standalone check requires the native read and arithmetic replay to give the same events. [The relay helper](../../../engine/src/flat/v5.rs) then recovers that tape by repeating just the deterministic read on the same bytes, without repeating the arithmetic. The relay waits for both workers and keeps the original left and right order. Both results must succeed. The extracted sequential conjunction remains the specification for this check. A proof of the Rust scheduling and advice boundary is still needed.

The witness and shape passes prepare the two children independently. Each child builds an ordered sequence of arithmetic, alignment and signer reductions while assigning its witness. The prover replays that sequence after committing, sampling challenges at the original transcript positions. The second child starts at the first child’s hash and arithmetic widths. A linear map deferred during replay keeps its original offsets and challenges. The verifier independently builds its equations from public inputs.

Each numeric signer assignment starts while the other worker checks admission and the child transcript. A cache entry must match the signer count, seed, key, ordered paths and product routing of the main computation. The main worker reserves three limbs per signer for the terminal values before building the rest of the equations. Large arithmetic segments fold adjacent pairs in blocks, with a serial finish on the remaining prefix. The final linear opening combines each fold with accumulation of the next round message.

For a committed Boolean gate `x² = x`, the signer fold keeps the sum of the squared operands weighted by their original gate selectors. In characteristic two, folding two rows at `t` updates the sum by adding `t²` times the sum of their two values. The identity applies to zero padding as well. Only three identical narrow auxiliary IDs select this path. Temporary linear expressions in the witness pass can share IDs. The final gate evaluation and transpose include every individual bit gate.

The prover also classifies pairs of Boolean operands from the public gate dependencies. For at least 128 signers the packed fold can use AVX2 and GFNI or little-endian ARM64 NEON. Workers check both operands at full width before using the packed representation. Blocks of 16 signers produce 65 coefficients for four rounds. The prover evaluates them as challenges arrive, then restores the remaining operands to the ordinary extension-field fold. Other cases use the ordinary path. Neither implementation changes the number or order of transcript messages. The tests compare each message and the final opening against dense computations, including incomplete blocks.

To transpose the top-level equations, split the gate index into low and high bits. Both the gate weight E and the selector R are products over these bits. The three coefficients are `mix × E × (R, beta, R × beta²)`. The implementation stores the selector point and expands the low and high factors separately. A gate with two constant-zero operands needs only the third coefficient. Three occurrences of the same wire can receive their sum in one operation. Signer dot products continue to use the dense table because several terms share one selector.

The top-level witness also separates checked zero triples, assigned bits, base operands and full extension values. A failed equality aborts witness generation. Replaying a segment of successful equalities still sends both zero coefficients per round, consumes every challenge and transposes the original wires.

The [signer reduction](../../../engine/src/flat/full/rows.rs) stores shared operands once per real signer row, with a separate template for each child. For supported 1,024-signer groups, some coordinates have the form constant plus bit. Keeping only their low bit subtracts the same field element in every row. The pair differences cancel it. The first lift recovers every required product and the terminal evaluation reads the original words. Ordinary scalar and extension paths remain available for other layouts. Signed votes keep their full ordered roster, signer bitmap and strict quorum checks.

The [auxiliary packer](../../../engine/src/flat/full/arith.rs) represents a checked contiguous run of narrow words as a start and a width. Its reverse pass forwards the original weights. The [alignment pass](../../../engine/src/flat/full/align.rs) applies the mixing factor to the byte basis once and sums disjoint chunks of the 64 transcript entries. The [signer transpose](../../../engine/src/flat/full/factors.rs) uses polynomial correlation with an explicit predecessor term at a block boundary. All three operations must preserve every occurrence in the original equations.

Tier zero on Linux x86-64 and on Apple Silicon with `CROSSLINK_NO_GPU=1` can use the accumulator as [temporary hash storage](../../../native-blake3/src/engine.rs) on a sufficiently large 49-lane trace. The accumulator is unused during hash reduction. Its borrowed prefix is zeroed before contributing to any weights. The same configurations can share the operands of repeated 1,024-row signer products. Set `CROSSLINK_SME_TRACE=1` to see the `blake3 scratch: backend=borrowed` and `signer extensions: backend=shared` paths. Other platforms and lower-memory modes retain dedicated storage.

On Linux x86-64 and Apple Silicon, tier zero prepares the two full signer groups directly in the buffer committed by WHIR. Each worker reuses one row of scratch space. The prover checks the predicted positions against the completed circuit layout before using them. If they differ, the ordinary packer reads the recorded rows and uses the actual layout. The [integration check](check.sh) compares tier zero with the ordinary tier-two path on the same full inputs.

On Apple Silicon, the [CPU transforms](../../../engine/apple-whir.patch) can store exactly 49 lanes for the full v5 pair. Merkle hashing still includes all the zero prefix bytes. This representation requires a retained codeword and an inactive GPU at layout selection. The first extension writes each complete group of rows to its final destination, then finishes smaller subtrees before hashing them. Tests check both transform orders, partial widths, scalar field products and the exact committed bytes.

On compatible Apple CPUs the prover can also use [SME2](../../../engine/SME.md#full-recursive-parent) to sum the weights selected by the signer bit gates and start the ring projection as soon as its inputs are fixed. An eligible worker can also use streaming SVE for fixed-length Merkle images. Set `CROSSLINK_SME_TRACE=1` to record completed matrix work. Repeat with `CROSSLINK_NO_SME=1` to check the fallback. Both proofs must match the same pinned bytes. These paths do not dispatch Metal kernels.

[Benchmark record](../../../measurements/2026-12-22-full-pair/README.md) · [Parent test vectors](parents.sha256)

See the [Intel and Apple v5 trials](../../../measurements/2026-12-22-v5/README.md) for the independent checks, timings and memory measurements on the same proof bytes.

For large tier-zero Intel parents the [split transform](../../../engine/intel-parent-lanes.patch) keeps the 49 active lanes and restores all padding before hashing and opening. [Direct assignment](../../../engine/src/flat/full/rows/emission.rs) writes selected signer operands to their final arrays. The [separate memory study](../../../measurements/2026-12-22-full-pair/MEMORY.md#intel-parent-with-direct-signer-storage-and-a-split-commitment) includes the individual changes, both confirmations and the timings of the independent readers. See the [new review questions](REVIEW.md#rec-10-and-the-intel-commitment) for the precise scope of the Lean claims.

## Active priorities

1. Maintain a median below **1 second on Intel** for two full 1,024-signer proofs under the 8 GiB limit. Compare builds on the same inputs in alternating order, isolate timed runs from other heavy work, and independently verify every parent. Preserve the checked baseline when an experiment does not hold up.
2. Target a median below **500 ms on Apple M4**. Focus next on WHIR commitment and opening. Continue to check SME dispatch against the fallback on the same hardware. Preserve the verified M4 Pro result with its exact source revision. Keep Linux ARM64 development measurements separate.
3. Reduce peak RSS in parallel with the Apple work. Measure live buffers and their lifetimes in full recursion first, then in flat v5 proving. Compare fresh processes in isolated, alternating pairs. Keep only reductions that preserve proof bytes and show no slowdown in either proving or standalone verification. Record the memory experiments separately.
4. Continue the independent Lean verifier, Charon and Aeneas correspondence, and official kernel replay. The [controller proof map](../../compact/v5/FULL.md#extracted-transcript-controllers) tracks exact coverage. The projected WHIR table and outer loops now agree with the specification. The [native opening and read log](../../compact/v5/FULL.md#native-observation-records) now have separate proofs. Next connect the remaining front and back callbacks to the complete adaptive schedule, then the native equation evaluator and the parent constraints. Retain separate evidence for accelerated kernels, host dispatch, and hardware execution. All seven [Metal questions](../../metal/README.md#audit-queue) remain pending, starting at M7-01.
5. Revisit an arbitrary number of fat pointers later. The current public inputs remain two ordered statements and the expected configuration. No larger fan-in, parent-as-child topology or alternative public commitment has been selected.

## Reproduce

Use the output folder from [the v5 fixture generator](../../compact/v5/cases/native.sh). With a checkout of the pinned leanVM source available to `engine/setup.sh`, run the following in this directory.

```bash
bash check.sh /absolute/new-output /absolute/v5-fixtures
```

This checks the input digests, builds the pinned engine in a separate tree, exercises the arithmetic, altered private openings and rejection tests, and produces three parents under an 8 GiB address space limit. A separate process receives only the two ordered public statements and parent. The [expected parent hashes](parents.sha256) are test vectors. The large case uses two distinct 1,024-signer votes at heights 10 and 11.

To use [the standalone example](../../../engine/examples/full_pair.rs) with a prepared engine, supply public statements from a trusted source.

```bash
cargo build --locked --release --example full_pair
exe=target/release/examples/full_pair
"$exe" prove A.public B.public A.v5 B.v5 parent.full
"$exe" verify A.public B.public parent.full
```

For five fresh CPU runs of the two full children, use [bench.py](bench.py) in this directory. To use the measured Intel configuration with the options shown, set `CROSSLINK_LOW_MEMORY=0` for the standalone example and supply `--threads 12 --tier 0` to the benchmark.

```bash
python3 -B bench.py /absolute/full_pair /absolute/v5-fixtures /absolute/new-output
```

For a paired comparison, supply a reference executable that uses the same parent encoding. Both executables must accept the pinned digest.

```bash
python3 -B bench.py /absolute/candidate /absolute/v5-fixtures /absolute/new-output \
    --runs 8 --threads 6 --tier 0 --compare /absolute/reference
```

The paired mode alternates both prover order and the order of the two verifiers for each candidate file. Use `--reference-first` to reproduce the earlier fixed verifier order. A separate reference process checks every proof. Each candidate parent also goes to the candidate verifier. The report includes the median per-pair percentage change in proving time, with a negative value indicating a speedup. The single-build mode with `--verifier` measures that verifier. The M4 Pro tests used six threads and tier 0, retaining the codeword. Other platforms keep the lower-memory tier 2 default.

The script checks the four input digests, expected signer counts, every parent digest, independent verification in a separate process, and rejection after reversing the statements. Pass `--verifier /absolute/other-build/full_pair` for an independent build. The measured interval includes checking the two standalone flat proofs on the relay. It excludes generating them. The wall time includes process and file overhead. Linux enforces an 8 GiB address space limit. macOS checks the observed peak RSS without imposing a virtual memory cap. Logs include memory, thread count, allocator settings, kernel and CPU. The summary retains all attempts and reports medians, plus counts of proofs below 5, 1 and 0.5 seconds. Linux CPU pressure describes the whole host.

### Profile-guided builds

[profile-pair.sh](profile-pair.sh) trains the compiler on four ordered pairs. The two large statements occur separately as duplicates and in reverse order. The fourth pair uses eight and sparse signers. The measured order `h10 h11` is held out, although its individual inputs occur in training. The program verifies each new parent with an independent executable and the instrumented build. It checks all eight input digests and the known sparse parent bytes. Training takes place before timing. Use separate fresh processes to verify the final executable on all [three pinned pairs](parents.sha256).

From this directory, provide a new absolute output path without spaces, the same fixtures as above, and the independently built reference executable. Rust's LLVM tools must match the compiler. The script supports native Linux x86-64 and Apple Silicon.

```bash
rustup component add llvm-tools-preview
bash profile-pair.sh /absolute/trained /absolute/v5-fixtures /absolute/reference
python3 -B bench.py /absolute/trained/full_pair /absolute/v5-fixtures /absolute/new-output \
    --runs 24 --threads 12 --tier 0 --compare /absolute/reference
```

Use six threads on the M4 Pro runner. Keep the compiler revision, binary and profile digests with each run. Compiler profiles are local build artifacts. Only the generated proof bytes have a cross-platform digest requirement.

## Evidence boundary

The [child-constraint audit](children/README.md) covers the source-projected
quorum controller, models for repeated-query routing and shared Merkle inputs,
and the named-roster child byte budget. Its results apply to each child
independently.

The [full-parent declaration review](REVIEW.md) links nine model questions to REC-10, REC-11 and REC-12. These cover the witness layout, selector weights, alignment, arithmetic packing, signer sharing, correlation, Apple packed rows and matrix projection. The checks cover word placement, fallback, arithmetic coefficients, row addressing and the padded Merkle leaf bytes. They leave translation from the native code, unsafe memory operations and cryptographic soundness open.

Stock Lean checks the private two-child relation, normalization, [recipient framing and caller policies](../../compact/v5/FULL.md#recipient-checks), and conditional correspondence for the portable relay driver. Its [extracted Rust roster digest](../../compact/v5/FULL.md#roster-hash-in-the-relay) agrees with the independent Lean definition on every admitted input. The [translated statement hash](../../compact/v5/FULL.md#statement-hash-in-the-relay) also agrees on all three input slices within the size cap. The native transcript now receives the proved seed, signer count and remaining bytes. Native transcript and algebra correspondence remain open. The new parent circuit, its lowering, the optimized native backend and the parent proof system still need end-to-end correspondence and security proofs. In particular, the batch check for word alignment, sumcheck batching, Fiat–Shamir, commitment, grinding completeness, honest attribution and lifetime budgets in both adversary models remain open. Successful examples and rejection tests do not discharge those obligations. The compiler, platform and available memory are separate assumptions. All technical audits remain pending.
