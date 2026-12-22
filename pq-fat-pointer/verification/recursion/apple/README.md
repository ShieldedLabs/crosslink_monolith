# Recursive checks on Apple Silicon

**Evidence and one model theorem. No production file changed. Human review pending for every declaration.** This folder holds what was run on a physical Mac against `dev` at `e4003a047`, how to run it again, and a map from each recursion requirement to its Lean statement, its Rust source, its hypotheses, its test evidence and what is still open. The [review queue](../REVIEW.md) and the [model readme](../README.md) remain the authority on scope.

## Machine and tools

MacBook Pro `Mac16,6`, Apple M4 Max (12 performance and 4 efficiency cores, 40 GPU cores, Metal 4), 128 GB, macOS 27.0 (26A428), native arm64. Xcode 16.2, Apple metal 32023.404, rustc 1.100.1, cargo 1.100.1, Lean 4.35.0 from elan with the dependencies of `formal/`, Python 3.15.2. Leap, Charon and Aeneas are not installed here, and there is no local Linux.

## What ran, and what did not

| Check | Result on this Mac |
| --- | --- |
| Model replay, stock Lean and `leanchecker --fresh` ([kernel.sh](../kernel.sh) `stock model`) | Passed with `declarations.txt` byte for byte. |
| [RecGuard](RecGuard.lean) built in that same new project, [audit](GuardAudit.lean) printed and replayed with `leanchecker --fresh` | Passed with [declarations.txt](declarations.txt): 41 checked declarations (4 definitions and 13 theorems by name, the rest generated helpers), axioms `propext`, `Classical.choice`, `Quot.sound`. |
| Full-parent replay ([kernel.sh](../kernel.sh) `stock full`) | Passed with `full/declarations.txt` byte for byte, including its per-module `leanchecker` run (`mac.sh ... full`). |
| Native agreement suite ([cases.sh](../cases.sh)) | Passed. The disposable instrumented build produced observations matching [cases.sha256](../cases.sha256), recorded on x86-64 Linux: 10 children and 11 parents accepted by fresh processes, 8 invalid inputs rejected. |
| Lean recomputation of those observations (the steps of [compare.sh](../compare.sh)) | Passed against [agreement.txt](../agreement.txt), with the negative control rejected at call 0, column 12. Stack limit 65,520 KiB, the macOS hard limit, where the script asks for 65,536. |
| Host replay (`stock host`), Charon and Aeneas extraction, `check.sh` as one command, Leap | **Not run.** The Aeneas dependency tree and the extraction tools are x86-64 Linux here, and `check.sh` needs bash 4. Use the Linux commands in the [model readme](../README.md#running-the-full-checks). |

RecGuard has its own audit and is not in the main inventory, because [the review browser](../../dashboard/progress.py) pins `declarations.txt` and `REVIEW.md` by digest against a release that only the Linux pipeline can regenerate. Folding it into `RecAudit.lean` is three lines there and one in `kernel.sh`.

[mac.sh](mac.sh) starts the team's scripts unmodified through `bash -O extglob` with a two-line `ln` on the path, and repeats the comparison steps with the stack at the hard limit.

```sh
bash apple/mac.sh /absolute/new-directory all
```

## The regression run

[regress.py](regress.py) proves children on the CPU (`CROSSLINK_NO_GPU=1`) and on the GPU paths (pool of 1, 2 or 4 threads, which turns on the NTT, sumcheck, dense row and transpose kernels, with `CROSSLINK_GPU_TRACE=1` so the trace shows which kernels ran), verifies each child in a separate process, merges them, and verifies each parent in a separate process inside a new directory holding only the ordered 238-byte statements and the parent. A rejection must be exit status 1. A signal, abort or timeout fails the run. The script does not read the reason for a rejection or refusal, so each is evidence of exit 1 on that input, not of a particular check firing. [The fixture tool](src/main.rs) uses the public test keys of `statement/examples/fixture.rs`, reproduces that fixture for `all desc` by construction (compared once by hand with `cmp` for 8 seats, not by the script), and adds sparse bitmaps and equal stakes.

```sh
cd pq-fat-pointer/verification/recursion/apple
cargo build --release --offline
python3 -B regress.py ../../../engine/target/release-lto/crosslink-engine \
  target/release/rec-apple-fixtures /absolute/new-directory all
```

| Parent | Profile | Children (signers) | Child provers | Parent bytes | Merge | Peak RSS | Altered inputs rejected |
| --- | ---: | --- | --- | ---: | ---: | ---: | ---: |
| `s2` | 1 | 2: 8, 8 | cpu, gpu4 | 256,682 | 0.04 s | 0.13 GiB | 11 |
| `s2dup` | 1 | 2: 8, 8 | cpu, cpu | 257,130 | 0.04 s | 0.13 GiB | 9 |
| `s2rosters` | 1 | 2: 8, 6 | cpu, cpu | 257,426 | 0.04 s | 0.13 GiB | 11 |
| `s3` | 1 | 3: 8, 6, 9 | cpu, cpu, gpu1 | 251,063 | 0.05 s | 0.17 GiB | 12 |
| `s3aba` | 1 | 3: 8, 8, 8 | cpu, gpu4, cpu | 251,159 | 0.05 s | 0.17 GiB | 10 |
| `s4` | 1 | 4: 9, 6, 8, 8 | gpu1, cpu, gpu4, cpu | 289,764 | 0.06 s | 0.21 GiB | 12 |
| `s5` | 1 | 5: 8, 8, 6, 9, 5 | cpu, gpu4, cpu, gpu1, cpu | 266,749 | 0.07 s | 0.25 GiB | 12 |
| `s6` | 1 | 6: 5, 5, 9, 6, 8, 8 | cpu, cpu, gpu1, cpu, gpu4, cpu | 284,042 | 0.08 s | 0.29 GiB | 12 |
| `s7` | 1 | 7: 8, 8, 6, 9, 5, 8, 8 | cpu, gpu4, cpu, gpu1, cpu, cpu, gpu4 | 315,399 | 0.08 s | 0.34 GiB | 12 |
| `s8` | 1 | 8: 8, 8, 6, 9, 5, 9, 6, 8 | cpu, gpu4, cpu, gpu1, cpu, gpu1, cpu, gpu4 | 336,668 | 0.08 s | 0.37 GiB | 12 |
| `s2rate2` | 2 | 2: 8, 9 | cpu, cpu | 162,026 | 0.04 s | 0.16 GiB | 11 |
| `s2rate3` | 3 | 2: 8, 9 | cpu, cpu | 134,482 | 0.05 s | 0.21 GiB | 11 |
| `s2rate4` | 4 | 2: 8, 9 | cpu, cpu | 127,450 | 0.05 s | 0.24 GiB | 11 |
| `f2` | 1 | 2: 1024, 1024 | gpu4 (9 trace kinds), cpu | 462,498 | 0.09 s | 0.17 GiB | 11 |
| `f2dup` | 1 | 2: 1024, 1024 | gpu4 (9 trace kinds), gpu4 (9 trace kinds) | 463,394 | 0.09 s | 0.17 GiB | 0 |
| `f3mixed` | 1 | 3: 1024, 600, 819 | gpu4 (9 trace kinds), gpu2 (9 trace kinds), gpu4 (9 trace kinds) | 524,847 | 0.42 s | 0.24 GiB | 12 |
| `f8` | 1 | 8: 1024, 1024, 1024, 1024, 1024, 1024, 1024, 1024 | gpu4 (9 trace kinds), cpu, gpu1 (9 trace kinds), default (2 trace kinds), cpu, gpu4 (9 trace kinds), cpu, gpu4 (9 trace kinds) | 1,050,080 | 0.79 s | 0.54 GiB | 0 |

22 children and 17 parents were accepted by separate processes, 169 altered inputs were rejected with exit status 1, and the prover refused 5 inputs: one child, nine children, mixed stack dimensions, a child offered under another statement, and exactly two thirds of the stake. [results.tsv](results.tsv) has the parent digests and the trace lines of each child's prover, and [run.txt](run.txt) the refusals and the summary line from the run's output (the 22nd child, two seats, appears only in the mixed-dimension refusal). The altered inputs flip one bit at offsets 0, 8, 9, 53, half the length and 40 from the end. `gpu1`, `gpu2` and `gpu4` are pools of that many threads with the GPU paths on; for 1,024, 819 and 600 signers their traces show NTT, transpose, first-round, dense-row, leaf and parent dispatches, and `default` (sixteen threads) shows leaves and parents only. `f2dup` and `f8` ran without the altered-input set.

What the run does not show: nothing here derives commitments, challenges or query positions independently, since the same engine proves and verifies. Independent recomputation is the [agreement run](../RecCases.lean), whose roots, challenges and terminal values come from the Rust driver. Small children dispatch no Metal kernel at all, because their buffers are below the registration threshold, so only the 1,024-signer rows are evidence about GPU-produced children.

## What RecGuard proves

`Packed.Reads` (the reduction prefix has the counted length) and `Follows` (the deferred queries follow the public ladder) were premises of every relay, size and assembly theorem. [RecGuard](RecGuard.lean) defines a guard on walks that depends only on public data (decidable in principle; the Lean definitions use classical choice and are not executable) and proves, for every model and every planned list of statements:

* `Guard.premises_iff`. The two premises hold for a replay exactly when the guard changes none of its successful deferrals.
* `Guard.reads`, `Guard.follows`. The guarded form of any replay satisfies both, with no hypothesis on the replay.
* `Guard.no_new`, `Guard.accepted_of_guarded`. The guard never admits a deferral or a parent the original refuses.
* `Guard.accepted_iff`. Under the two premises the original and guarded verifiers accept the same parents.
* `Guard.from_openings`, `Guard.assemble`. The ordered relay and the assembly results for a guarded verifier, with `NativeBridge` for the guarded model and the body prover as the remaining premises of those kinds. Moving either to the unguarded verifier goes through `accepted_iff`, so needs both shape premises again.

This removes no assumption about the Rust code. It turns two universally quantified premises about replays into one statement of a specific form, that the native replay passes a finite public check on every successful run, which is what the agreement run measures for prefix length, depth and query count on its 10 children. The row shape and the kind of each query are part of `Fits` and are not separately asserted by that runner. Axioms: `propext`, `Classical.choice`, `Quot.sound`.

## Requirement map

Lean names are in `RecursiveV3` unless qualified. "Open" lists what no checked statement covers on this revision.

| Item | Lean statement | Rust source | Hypotheses carried | Test evidence | Open |
| --- | --- | --- | --- | --- | --- |
| REC-01 each position | `quorum_at` | `flat/recursion.rs` verifier loop | `exactBody`, `valid` (flat soundness per child) | Exactly two thirds refused. `s2dup`, `f2dup` accepted as two occurrences | Flat soundness, the body argument |
| REC-02 inputs | `Schedule.plan_iff`, `Schedule.public_checks` | `recursion.rs` plan and admission | none beyond the frame | Arities 1 and 9 and mixed dimensions refused. Arities 2 to 8 accepted | Rest of native admission |
| REC-03 relay | `Relay.from_openings`, `Guard.from_openings` | `recursion.rs` writer | `NativeBridge`, and `Reads`, `Follows` or the guard | Parents built from public children only | Extraction of openings, honest attribution |
| REC-04 forwarding | `Credit.without_result` (optional route) | none | proof-route only | Parents verified with no child files present | Joint experiment |
| REC-05 completeness | `assemble`, `Guard.assemble` | `recursion.rs` prover | `build`: the body prover succeeds within the cap, including grinding | 17 parents generated here, 11 in the agreement run | Finite 17-bit grinding and generation for all supported inputs. Samples are not a completeness proof |
| REC-06 rosters | `Reader.read_iff`, `Reader.roundtrip` | `recursion.rs` reader | v3 accepts references | The A, B, A pair in the model readme | The explicit-roster successor format |
| REC-07 claims | `failure` (case split, no bound) | none | none | none | Classical and quantum bounds, aggregate unforgeability |
| REC-08 framing | `Reader.read_iff`, `Reader.rejected`, `seed_injective`, `Schedule.binds`, `unique_input` | `recursion.rs` frame and seed | equality of pre-hash bytes, not digest binding | Truncation, trailing byte, flipped tag, header, prefix and body bits all rejected with exit 1 (169 altered inputs) | Digest binding, consumption inside the opaque body |
| REC-09 handoff | `discharge_iff`, `one_level` | `blake3-whir.patch` deferred walk | the walk is given | Agreement run: obligations per level on observed walks | Producing the walk from a native proof: sumchecks, grinding, Fiat-Shamir, terminal checks |
| REC-10 sparse paths | `Circuit.wired_iff`, `Circuit.opening_at`, `padding_iff`, `leaf_iff`, `Physical.auth` | `recursion/tree.rs` | placement given | 42 trees and 39,697 calls recomputed in Lean | Placement derived from the builder |
| REC-11 rows | `projected`, `batched_iff`, `individual_iff`, `Physical.projection` | `recursion/tree.rs` | basis and encoding given | Row checks recomputed in Lean | Concrete field instantiation, injective word embedding |
| REC-12 batching | `Interactive.forest`, `Destinations.local_bound`, `Physical.local_bound` (55 / 2^192, interactive, fixed instance) | `recursion/tree.rs` links | independent uniform challenges, correct terminal comparison, committed table | none beyond acceptance | Commitment binding, Fiat-Shamir, grinding, adaptive and quantum security |
| REC-13 reconstruction | `Packed.complete`, `Relay.accepted`, `Capacity.forest_bound`, `frame_limit`, `Guard.premises_iff` | `recursion.rs` | `NativeBridge`; shape premises now equivalent to guard invariance | Eight full children: 1,050,080-byte parent, verified. Prefix 145,504 bytes for 1,024 signers | `NativeBridge`, generation |
| REC-14 correspondence | `HostProof` (not replayed here), audits | `host/geometry.rs` projection | projection boundary | Agreement digest reproduced on arm64 macOS | Loops, memory, compiler, extraction of the verifier |

**A size fact to keep in view.** The eight-child parent of 1,024-signer votes is 1,050,080 bytes, 1,504 bytes over 1 MiB as a whole wire. Each child record and the body are separately inside their own bounds, and `frame_limit` allows 9,438,192 bytes for the envelope, so the engine accepts it. A single 1 MiB cap on the entire certificate would reject this supported case. REC-06 already records that such a cap would be a different requirement.
