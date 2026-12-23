# M7 · The nine Metal kernels on Apple hardware

**Empirical evidence only. Verification code only.** This directory holds a
standalone test crate and a script. Nothing here is built into the prover, and
no production file was changed for it. It answers one question that the
[Lean pilot](../README.md) and its CPU comparisons cannot: on a physical Apple
GPU, does each kernel return the words its definition prescribes? It proves
nothing about inputs it did not run. The [M7 plan](../../METAL.md) tracks the
formal claim.

Measured revision: `e4003a0474a064d54452417f7e736788880b5ca5` (`dev`), shaders
and host code under [`engine/metal`](../../../engine/metal) unmodified.

## Result

No disagreement was found. Every compared output word matched its reference.

| Kernel | Executed on the GPU and matched | Refused by the host | Declined (None) | Failed | Compared nothing |
| --- | ---: | ---: | ---: | ---: | ---: |
| `chain` | 10,033 | 267 | 0 | 0 | 201 |
| `ntt_transpose` | 10,800 | 1,313 | 388 | 0 | 0 |
| `ntt_pass1` | 16,465 | 844 | 453 | 0 | 9,724 |
| `ntt_pass2` | 12,372 | 667 | 338 | 0 | 9,724 |
| `ntt_pass3` | 21,103 | 1,138 | 606 | 0 | 9,724 |
| `transpose` | 20,124 | 391 | 387 | 0 | 0 |
| `histograms` | 10,094 | 207 | 200 | 0 | 0 |
| `reduce_sums` | 10,094 | 207 | 200 | 0 | 0 |
| `dense_rows` | 10,030 | 184 | 187 | 0 | 0 |

"Executed" means the public API reported GPU execution and the output buffer,
filled with a poison pattern beforehand, equals the reference word for word.
"Refused" is an assertion or a `None` for an unsupported shape before any
dispatch. "Declined" is `None` for a supported shape in memory the GPU cannot
see, with the output untouched: the caller's cue to use the CPU. "Compared
nothing" counts cases whose dispatch ran with nothing to check (an encode of
zero layers; a tree asked to keep no level). Raw tallies:
[`results/plain-*.tsv`](results/).

A **mutation check** flips one bit of each GPU output before comparing:
2,830 of 2,830 corrupted outputs were reported, none slipped through.

**Production shapes**, once each, all matching
([`results/plain-large.tsv`](results/plain-large.tsv)): the base encode of
1,024 signatures (2^22 rows of 56 words from layer 1, after a 54-lane GPU
transpose), the first rounds of 8,976 planes, 4,488 dense rows, and `chain`
over 2^22 registered leaves of 448 bytes with twelve parent levels.

### With Metal's validation layers

| Kernel | Layers | Executed and matched | Diagnostics |
| --- | --- | ---: | --- |
| `chain` | API and shader validation | 1,908 | none |
| `ntt_transpose` | API validation alone | 1,736 | none |
| `ntt_transpose` | shader validation alone | 1,736 | none |
| `ntt_pass1` | API validation alone | 1,915 | none |
| `ntt_pass1` | shader validation alone | 1,915 | none |
| `ntt_pass2` | API validation alone | 1,445 | none |
| `ntt_pass2` | shader validation alone | 1,445 | none |
| `ntt_pass3` | API validation alone | 2,468 | none |
| `ntt_pass3` | shader validation alone | 2,468 | none |
| `transpose` | API and shader validation | 1,917 | none |
| `histograms` | API and shader validation | 959 | none |
| `reduce_sums` | API and shader validation | 959 | none |
| `dense_rows` | API and shader validation | 958 | none |

One diagnostic needs explaining. With **both** layers on, pipeline validation
aborts `ntt_pass3` and `ntt_transpose`:

```text
validateComputeFunctionArguments:1272: failed assertion `Functon(ntt_pass3): total used threadgroupMemoryLength(35840) must be <= 32768.'
validateComputeFunctionArguments:1272: failed assertion `Functon(ntt_transpose): total used threadgroupMemoryLength(65536) must be <= 32768.'
```

The sources declare 17,920 bytes (`base[7*64]` and `tables[7*256]` of `ulong`)
and 32,768 bytes (`tile[128*32]`). The reported figures are exactly double:
shader validation's instrumentation doubles threadgroup memory, and the API
layer then measures the instrumented function. With either layer alone both
kernels pass and match, so these two families were run once under each layer
instead. This is an artifact of combining the layers, not a violation by the
production pipelines. It does show a fact worth recording: **`ntt_transpose`
uses exactly this device's `maxThreadgroupMemoryLength` (32,768 bytes)**. A
device with a smaller limit would fail to build that pipeline, and the host
would then return `None` for every NTT entry point (`Context::ntt`), which is
the CPU path. No other diagnostic was printed by either layer for any kernel.

### Full proofs

[`proofs.sh`](proofs.sh) proves one batch with `CROSSLINK_NO_GPU=1` and again
under four GPU configurations, and records for every run, and now fails on any bad row: exit status, a
proof written by that run, `cmp` with the CPU proof, `flat verify` of both in
separate processes, and the kernels that run's own `CROSSLINK_GPU_TRACE`
reports.

* **124 comparisons, all byte-identical and all verified**: 100 at 1,024 signatures (25 heights), 12 at 256 and 12 at 128 (3 heights each), under 1, 2 and 4 pool threads with the default gates and under 16 threads with `CROSSLINK_GPU_NTT=1 CROSSLINK_GPU_PLANES=0.5 CROSSLINK_GPU_DENSE=1`.
* **16 more with `CROSSLINK_GPU_CHECK=1`** (8 at 1,024, 4 at 256, 4 at 128), also identical and verified.
* **Every one of those runs traced all six host calls**: `gpu leaves:`, `gpu parents:`, `gpu ntt:`, `gpu transpose:`, `gpu first rounds:` and `gpu dense rows:`. Which NTT pass widths that covers follows from the layer ranges in the first height's traces (kept by the script in its work directory, not committed; later heights have the same shapes): at 1,024 signatures the encodes have 21, 17, 13, 9 and 5 layers and at 256 they have 19, 15 and 11, so all three pass kernels ran; at 128 they have 18 and 14, so `ntt_pass1` did not run in those twelve proofs.

Per-run rows: [`results/proofs.tsv`](results/proofs.tsv) and, with
`CROSSLINK_GPU_CHECK=1`, [`results/proofs-check.tsv`](results/proofs-check.tsv).
In the checked runs the prover's own comparison of every assembled plane with a
CPU-only pass reported `0 planes with differing sums, 0 planes with differing
pairs` each time. Trace mode waits on every GPU step, so no timing was taken
from these runs.

## What each case does

`fuzz` drives the Metal crate's public API, the same functions the prover's
callers use, with a deterministic generator (splitmix64 keyed by the master
seed, the family name and the case index). Values are zero, one, all ones,
alternating, sparse, dense or random. Buffers are slices of two reused
registered arenas at random word offsets, so buffer reuse, nonzero offsets and
repeated dispatches in one process are part of every run.

| Family | Entry point | Shapes | Reference |
| --- | --- | --- | --- |
| `chain` | `tree`, `Tree::leaves`, `Tree::leaves_copied`, `Tree::levels` | 1 to 8 blocks; 1 to 4,096 leaves in up to six batches with random boundaries, out of order, each from registered memory or through the staging copy at an odd address; keys zero, all ones, random, or the chaining value after a 1 to 8 block prefix with the start flag clear; parents when the tree has more than 1,024 leaves; every level kept, upper levels only, or none | A BLAKE3 compression written here from the specification. Its keyed hash of 1 to 16 blocks equals `blake3` 1.8.9 (self-test), and in each case three leaves and one parent per level are also compared with `blake3::keyed_hash` wherever the input is a keyed hash |
| `ntt_transpose` | `ntt::transpose_lane_major` | 2^5 to 2^11 rows; rows of 1, 3, 5, 8, 16, 31, 32, 33, 48, 56, 63, 64, 65, 127, 128 words; 1 to all lanes | Index arithmetic: lane t of a row is message block `row_words - 1 - t`, the leading lanes zero |
| `ntt` (`ntt_pass1`, `ntt_pass2`, `ntt_pass3`) | `ntt::encode_in_place` | 2^1 to 2^10 rows; 1 to 200 lanes; 0 to 9 layers, so every pass width and every residual pass; the word after the buffer checked untouched | Twiddles from the definition (s_i(x) is the product of x + u over the span of the first i basis elements, normalized at the next one), GF(2^64) by PMULL checked against a bitwise product; a layered transform; and, up to 2^6 rows of 8 lanes, **direct evaluation of the polynomial at every point** |
| `first_rounds` (`transpose`, `histograms`, `reduce_sums`) | `sumcheck::first_rounds` | 1, 2, 3, 31, 32, 33, 63, 64, 65, 255, 256, 257 planes; the last plane full, one call, 63 calls or random; stride exact or with slack; traces of valid compression rows, valid rows with garbage beyond the active calls, or any value class; weights of any value class | Per plane: every adder's two inputs recomputed per call from the row's words (x = a ^ cin, y = b ^ cin, cin = carry << 1, the carries read as given), bit-sliced into the gate pairs; then for each of the 260 key bits the XOR of the weights of the gates with that bit |
| `dense_rows` (`transpose`, `dense_rows`) | `sumcheck::dense_rows` | 1 to 129 rows around 16, 32, 64, 128; the last row full, one call, 65 calls or random; tables that are the byte tables of a random eq, arbitrary random tables, or identity tables | Bit columns of the 128 calls by plain indexing, then the sixteen table entries XORed; the selector word against `ones[n]` |

`transpose` writes a private buffer nothing can read back, so it is observed
through its consumers. The identity tables make `dense_rows` return each
128-call bit column unchanged, which checks every coordinate `transpose`
produced (3,309 cases). `histograms` and `reduce_sums` are only
observable together.

### Reference logic shared with the implementation

* The **key words of a gate** (`refs::masks`) are transcribed from
  [`columns.rs`](../../../native-blake3/src/sumcheck/columns.rs). The sums are
  therefore checked against "the weights of the gates whose key, as
  `columns.rs` defines it, has bit b", not against an independent statement of
  what the sumcheck needs. The gate pairs, the trace layout and the summation
  are independent.
* The **layer order and index convention** of the transform are fixed
  independently only up to 2^6 rows, by polynomial evaluation. Larger sizes
  use a layered reference that agrees with it there. The Metal crate's
  `ntt::reference` (same author as the kernel) is used only as a second oracle
  in the self-test.
* `blake3` 1.8.9 is the crate the engine's own test uses. The scalar
  compression here was written separately and agrees with it.
* The message schedule is generated from the BLAKE3 permutation and compared
  with two rows of the table in `blake3.metal`.

## The environment flags, read against the source

| Flag | Where it is read | What it does |
| --- | --- | --- |
| `CROSSLINK_NO_GPU` | `engine/metal/src/lib.rs` (context init, `warm`) | No Metal context: every entry point returns `None` or false and callers keep the CPU. Also read by `engine/src/flat/full` |
| `CROSSLINK_GPU_TRACE` | Metal crate only | Prints one line per tree, encode, transpose, first-rounds and dense-rows call. In the first rounds it also **waits after each step**, so traced timings are not production timings |
| `CROSSLINK_GPU_NTT` | `ntt::wanted` | `1` or `0` decides; otherwise pools of at most four threads. Applies only when the codeword is kept whole and is at least 64 MiB |
| `CROSSLINK_GPU_PLANES` | `sumcheck::plane_share` | A fraction of the planes for the GPU; default 0.7 up to two threads, 0.5 at three or four, 0 above. It also decides whether the witness stack and the gate storage are GPU-shared, so it gates `dense_rows` and the GPU message transpose too |
| `CROSSLINK_GPU_DENSE` | `sumcheck::dense_wanted` | `1` or `0`; otherwise at most four threads. Runs only when the gate storage is shared, that is when the plane share is nonzero |
| `CROSSLINK_GPU_CHECK` | `native-blake3/src/sumcheck.rs` | Diagnostic: compares every assembled plane with a CPU-only pass and prints the count of differences. It does not stop the proof |

**A default proof on all sixteen threads runs `chain` only.** The other eight
kernels run by default only with four pool threads or fewer, or when forced as
in the `t16forced` configuration. A `gpu leaves:` or `gpu parents:` line is
evidence of Merkle hashing and nothing else. Small commitments (under 2^16
leaves) and unregistered buffers under 64 MiB stay on the CPU or go through
the staging copy (`1 copied blocks` in a trace).

## Machine and toolchain

| | |
| --- | --- |
| Machine | MacBook Pro `Mac16,6`, Apple M4 Max, 128 GiB, native arm64 process |
| Metal device | `Apple M4 Max`, registry id `0x1000004be`, unified memory, `maxThreadgroupMemoryLength` 32,768 |
| System | macOS 27.0 (26A428), Xcode 16.2 (16C5032a) |
| Shaders | Compiled at build time by `engine/metal/build.rs` with `xcrun -sdk macosx metal -O2` (Apple metal 32023.404) and `metallib`, embedded with `include_bytes!`; no runtime compilation ran |
| Rust | rustc 1.100.1, release profile with overflow checks and debug assertions on in this crate |

## The recovered host, and forced failures

**Rerun and fault injection against `dev` at `f4b2f0389`, which carries the host recovery of `ea2d2b06b`.** Everything above this section was measured at `e4003a047`, before that change.

* **Rerun.** `fuzz --kernel all --cases 10000 --seed 20261224` and the production-shape cases match with no failure ([recovered-plain.tsv](results/recovered-plain.tsv), [recovered-large.tsv](results/recovered-large.tsv)). [`proofs.sh`](proofs.sh) at 1,024 signatures over ten heights passes: 40 comparisons, each byte for byte the CPU proof, verified, and tracing all six host calls ([recovered-proofs.tsv](results/recovered-proofs.tsv)).
* **Forced failures on the device.** Every Metal allocation, copy, registration and command completion of the host goes through `engine/metal/src/checked.rs`. [`faults.sh`](faults.sh) builds a disposable copy in which each of those four functions can be told, by call index, to report failure; the checkout and production are not touched, and the copy's only source difference is that one file. [`faults.py`](faults.py) counts the calls of one proof, then proves again with one call failed, and with every call from an index on failed, under pools of 1 and 4 threads and under 16 threads with the GPU paths forced. Each faulted run must exit 0, report that its fault fired, write the bytes of the production engine's CPU-only proof, and be accepted by the production verifier in a separate process.

| Signatures | Host calls in one proof (allocate, copy, register, completed) at 1 / 4 / 16 threads | Faulted proofs | Not identical or not verified | Fault did not fire |
| ---: | --- | ---: | ---: | ---: |
| 256 | 15, 136, 4, 62 / 15, 208, 4, 98 / 15, 496, 4, 242 | 321 ([faults-256.tsv](results/faults-256.tsv)) | 0 | 0 |
| 1,024 | 15, 175, 6, 80 / 15, 295, 6, 140 / 15, 775, 6, 380 | 150 ([faults-1024.tsv](results/faults-1024.tsv)) | 0 | 0 |

At 256 signatures every index of `allocate` and `register` and 40 evenly spaced indices of `copy` and `completed` were failed; at 1,024, twelve of each. The last column of each results file lists the GPU stages that still ran in that proof, so the recovery is seen to be partial where it should be: after most single failures the other kernels still dispatch, and with every completion or copy failed from the first call no GPU stage reports and the proof is the CPU's.

What this does and does not show. A failed allocation or copy is work that truly did not run, and the proof still came out right, which exercises the CPU rebuild of that stage from intact inputs, including the NTT's refill of block 0 and the rebuild of the GPU's plane prefix. An injected completion failure reports failure for a command that did complete, so it exercises the same recovery code but not a GPU that left wrong data behind; no way to make the device fail a command on request was found. The call order between threads is not fixed, so an index names a different call site from run to run at 4 and 16 threads. Nothing here tests a device that fails without reporting it.

```sh
engine=$(bash faults.sh /absolute/new-build-directory)
python3 -B faults.py "$engine" ../../../engine/target/release-lto/crosslink-engine \
  ../../../statement/target/release/examples/fixture /absolute/new-run-directory 256 40
```

## Reproduce

On an Apple silicon Mac, from `pq-fat-pointer/verification/metal/hardware`,
after `engine/setup.sh` (the Metal crate has no leanVM dependency, but the
proof script needs the engine):

```sh
cargo build --release --offline
fuzz=target/release/fuzz
$fuzz --kernel all --cases 600 --seed 7 --mutate
$fuzz --kernel chain --cases 10500 --seed 20261222
$fuzz --kernel ntt_transpose --cases 12500 --seed 20261222
$fuzz --kernel ntt --cases 52000 --seed 20261222
$fuzz --kernel first_rounds --cases 10500 --seed 20261222
$fuzz --kernel dense_rows --cases 10400 --seed 20261222
$fuzz --kernel none --cases 0 --seed 20261222 --large
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 $fuzz --kernel chain --cases 2000 --seed 20261223
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 $fuzz --kernel first_rounds --cases 1000 --seed 20261223
MTL_DEBUG_LAYER=1 MTL_SHADER_VALIDATION=1 $fuzz --kernel dense_rows --cases 1000 --seed 20261223
for layer in MTL_DEBUG_LAYER MTL_SHADER_VALIDATION; do
  env $layer=1 $fuzz --kernel ntt_transpose --cases 2000 --seed 20261223
  env $layer=1 $fuzz --kernel ntt --cases 6000 --seed 20261223
done
```

`--large` needs about 6 GiB. A failing case prints the kernel, seed, case
index, shape, the first divergent word with both values and its replay line,
`fuzz --kernel K --seed S --case I`, and writes the same to
`$CROSSLINK_HW_SCRATCH/fail-K-S-I.tsv`. The case is regenerated from those
three values alone. The binary exits nonzero on any failure, without a Metal
device, in a non-arm64 process or with `CROSSLINK_NO_GPU` set; off macOS it
reports itself unsupported and tests nothing.

Full proofs, from `pq-fat-pointer/engine` with the engine and the fixture tool
built as in the [engine README](../../../engine/README.md):

```sh
h=../verification/metal/hardware
bash $h/proofs.sh target/release-lto/crosslink-engine ../statement/target/release/examples/fixture \
  "$(mktemp -d)" "$(mktemp -d)/proofs.tsv" 1024 100 25
```

## Not covered

* Any device other than this one, any other macOS, driver or Metal compiler
  version, and runtime shader compilation (the fallback when no Metal
  toolchain was present at build time).
* Concurrent calls into the Metal crate from several threads, the overlap of
  the leaf dispatches with a CPU encode still writing the codeword (the
  full-proof runs exercise it at 1,024 signatures but do not vary it), and
  error paths inside Metal: allocation failure, a command buffer that
  completes with an error, device loss. The host never reads a command
  buffer's status.
* `histograms` and `reduce_sums` separately, and `transpose` except through
  its two consumers.
* Shapes larger than the production ones, more than 257 planes or 129 rows
  outside the single production-size cases, and 32-bit index overflow at the
  host boundary (`first_rounds` and `dense_rows` pass counts as `u32` without
  a check; the largest supported trace, 2^20 calls, stays far below it).
* The meaning of the key words (shared with `columns.rs`, above) and any
  claim about proofs other than the batches run here.
* Timings. Nothing here is a benchmark.
