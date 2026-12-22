# The first sumcheck rounds on the Arm matrix unit

The BLAKE3 call sumcheck's first four rounds need, for each plane of 64
calls, 260 sums of the 10,752 gate weights: for each of the 260 key bits
that `columns.rs` derives from a gate's inputs, the XOR of the weights of
the gates whose bit is set. On x86-64 BitFold computes them from byte
tables; on ARM64 two passes of byte histograms did, about 160 ms of the
1,024-signature proof on an M4 Max, the largest single cost of the proof.

Over GF(2) the 260 sums are one bit-matrix product: the 260 x 10,752 key
matrix times the 10,752 x 192 matrix of weight bits. The Scalable Matrix
Extension's `BMOPA` accumulates, for a 16 x 16 tile of 32-bit counts, the
popcount of the XNOR of each pair of 32-bit lanes of two vectors. With a
lane holding one key bit of the 32 gates of an adder, and the weights
sliced the same way, one instruction advances 16 key bits against 16
weight bits over one adder, and 68,544 of them finish a plane. The parity
of each count, corrected for the XNOR's complement by the key bit's and
the weight bit's totals, is a bit of a sum.

## What changed

* [sme/](sme/src/lib.rs), package `crosslink-sme`, holds the kernel as one
  `asm!` block that enters streaming mode, runs 2 x 2 tiles of key and
  weight slices over the groups, stores the raw tile rows, and leaves
  streaming mode, so the compiler never sees a streaming instruction. It
  detects SME2 at run time (`hw.optional.arm.SME_BI32I32` on macOS, the
  `sme2` feature on Linux) and `CROSSLINK_NO_SME` turns it off. Its
  `lanes` module is the NEON eight-lane type the preparation uses.
* `native-blake3/src/sumcheck/sme.rs` prepares a plane. The gate inputs
  come word-sliced for free: gate i of an adder has x = operand bit i +
  carry into bit i, so the 32 x inputs of a call's adder are the operand
  word XOR the carry word shifted up by one, and `circuit::adder_operands`
  runs the compression's schedule once per eight calls to produce them.
  Each key bit is the product of the XORs of the two inputs over a subset
  of the 64 calls, the same subsets as `columns::masks`, which a test
  checks bit for bit. No 64 x 64 bit transposes are needed. The weights
  are sliced once per transcript.
* The sums come back as the four key words' bit sums and the tail's, the
  shape `columns::unpack_sums` already takes, so rounds 1 to 3 interpolate
  from them as on x86-64 and round 2's histogram pass disappears.
* The gate pairs that rounds 4 to 6 read, each gate's 64 call bits in one
  word, come from a NEON transpose of the same operand words
  (`lanes::calls_to_gates`), so neither the bit-sliced circuit nor the 186
  input transposes of a plane run on this path.

## Full recursive parent

The tier-zero Apple CPU prover [writes signer rows directly into the committed stack](src/flat/full/proof.rs). Its [WHIR patch](apple-whir.patch) uses NEON polynomial multiplication for fixed transform coefficients and mixed products. The retained 49-lane CPU codeword avoids seven unused words per row. The hash still covers the full zero-padded image. The extension transform finishes and hashes smaller blocks together. These optimizations do not require SME. `CROSSLINK_NO_SME=1` isolates the effect of the matrix instructions. To measure CPU execution without Metal, also set `CROSSLINK_NO_GPU=1`.

The two-child relay can use the matrix unit at three stages. The existing BLAKE3 reduction handles 472 planes for the two full children. The [signer reduction](src/flat/full/rows/diagonal.rs) treats each row as 3,793 bits that select 192-bit field weights. It packs 32 gates per group, transposes the weights once per child and feeds 256 signer rows plus four extra rows to each matrix call. Empty positions and the last gate group are zero padded. Correcting the XNOR counts before taking parity yields the same XOR sums as the CPU path. Each full child needs four matrix calls. The new dispatch is limited to Apple ARM64 with the required hardware features and a 64-byte streaming vector length.

The [early ring projection](src/flat/full/proof/early.rs) starts as soon as the hash reductions have fixed the low point. Two workers read disjoint parts of the same immutable stack while the original arithmetic session advances the transcript. Each complete 49-lane input in this benchmark uses 1,568 projections of four interleaved planes. [The opener](apple-projection.patch) accepts these precomputed values only for the matching ring and stack geometry. The ordinary opening path handles other shapes. The [Lean model](../verification/recursion/full/FullProjection.lean) proves the parity correction and the regrouped equality with the direct projection for the modeled counts.

The [fixed-image hasher](sme/src/stream.rs) also uses streaming SVE. One worker can hash sixteen equal-length BLAKE3 images at a time. Other workers can use [four independent NEON lanes](sme/src/neon.rs) when the ARM SHA3 extension is available. The assembly uses its rotate and XOR instructions to implement standard BLAKE3. Every remaining row uses the platform hasher. The [NEON assembly check](sme/verify/check_neon.md) compares the emitted round sequence, row addressing and bit selections with the reference operations. The accelerated path checks the required CPU features, the streaming vector length on the executing thread and the extent of complete rows. A process-wide feature result never substitutes for the thread's vector length. The environment setting is read on the first dispatch. Use a fresh process to change it.

Run a [full parent](../verification/recursion/full/README.md#reproduce) once with `CROSSLINK_SME_TRACE=1`. A completed accelerated run shows `blake3 planes: backend=sme`, two `signer diagonal: backend=sme` lines, `whir ring: backend=sme-early` and `blake3 fixed: backend=streaming-sve`. Repeat in a fresh process with `CROSSLINK_NO_SME=1`. The independent NEON fold for packed products and the four-row fallback remain enabled on both runs. On a supported CPU, look for `blake3 fixed: backend=neon-xar` on the fallback path. Check both digests against [the same vector](../verification/recursion/full/parents.sha256). The [measurements](../measurements/2026-12-22-full-pair/README.md) distinguish the full parent from a standalone signature proof.

The [streaming assembly check](sme/verify/check_stream.md) compares the compiler's emitted permutation, rounds and transposes to a second implementation under explicit instruction assumptions. The scalar XNOR emulator and hardware tests exercise concrete inputs. Neither check proves dispatch safety or execution by the physical processor. The Lean model still needs a proof connecting the actual Rust buffers to its input arrays.

## Measurements

Apple M4 Max, 1,024 signatures, height 10. The machine sustains about 8.2
billion `BMOPA` per second over all cores, reached with eight threads, so
the kernel's floor is 75 ms for the 8,976 planes; the rest of the cores
prepare the next planes meanwhile.

| | Rounds 0 to 3 | Sumcheck stage | Prove (median of 6, interleaved) |
| --- | ---: | ---: | ---: |
| Byte histograms (ARM64 before) | 163 ms | 0.325 s | 0.630 s |
| SME | 97 ms | 0.257 s | 0.564 s |

In the acceptance harness ([ARM64.md](ARM64.md)) the fresh 1,024-signature
proof went from 0.697 s to 0.601 s and the warm one from 0.639 s to
0.541 s, with the sumcheck stage at 0.281 s instead of 0.378 s.

Six interleaved pairs, six wins, every proof byte-identical to the
reference. Round 0 stays at about 97 ms after the bit-sliced circuit and
the input transposes were removed from it, so it is bound by the unit's
rate in situ, below the 8.2 billion a second it reaches alone: the
preparation of the next planes on the other cores shares the caches the
kernel streams its keys and weights through.

Where it does not pay: the dense row build of round 7 is a product with a
128-deep reduction whose 32-bit counts would be four times the rows they
produce, and rounds 4 to 6 need field products per gate that the unit does
not do, so those stay on the CPU.

## Lessons from BLAKE3-Servil

The SME2 kernels of [BLAKE3-Servil](https://github.com/servil-software-factory/BLAKE3),
written under Zooko's direction for the same chips, and its history of
about four hundred SME commits, say what to expect of the unit:

* **Check the streaming vector length.** Their kernels read `rdsvl` and do
  work only at 64 bytes, falling back to NEON otherwise. This kernel's tile
  layout assumes the same, so `available` now requires it too
  (`hw.optional.arm.sme_max_svl_b` is 64 on the M4 Max, and the test
  checks the live value).
* **Three units, driven from few threads.** Their measurements on an M4 Max
  found three SME units and that "with every core busy the chip's power
  sets the pace": more threads on the units add heat, not throughput. One
  thread holds the SME2 turn and the rest hash on NEON. Here the unit's
  8.2 billion `BMOPA` a second is reached by eight threads alone and falls
  to about 6.3 billion beside the other cores' preparation. Their turn does
  not carry over as it stands: one thread issues `BMOPA` at about a third
  of a unit's rate, so eight kernel threads are needed for three units, and
  a pipeline of preparing workers feeding eight kernel threads gained 3 ms
  on the 90 ms round ([ARM64.md](ARM64.md)). The unit's slow state after
  other work, which they measured at about a quarter, is likely what the
  in-situ rate shows, but back-to-back kernels from few threads did not
  recover it here.
* **Mode switches and drains cost.** They measured about 1 us for a
  NEON-to-SME2 or SME2-to-NEON transition on the M6 and about 0.2 us for
  the unit's slow state after other work between kernels, and replaced
  per-row `ZA` extractions and partial stores with full 64-byte row stores.
  This kernel enters and leaves streaming mode once per plane and stores
  raw tile rows for the same reason; its per-row `mova`, `orv` and `fmov`
  first draft was two to three times slower.
* **Prove the assembly.** Their kernels are checked against the
  specification with symbolic proofs (Z3 over the assembled instructions,
  the compression's definition from Lean). This kernel now has one too,
  below.

## The proof

[sme/verify/prove_kernel.py](sme/verify/prove_kernel.py) reads the
kernel's instruction text out of `sme/src/lib.rs`, interprets it with a
model of each instruction (`ld1w`, `bmopa`, `zero`, `str za`, the moves,
adds, flag-setting subtractions and backward branches) over symbolic
inputs, every key, tail and weight word a free 32-bit variable, and proves
with Z3 that:

1. the count the kernel stores at `count_index(groups, word, bit, t)` is
   the sum over the groups of the popcount of the XNOR of key word
   `(word, bit)` and weight bit `t`, for all 49,152 of them, and the 768
   tail counts at `tail_count_index` likewise;
2. every word of the layout the caller reads is written exactly once, no
   other word is written, and every read lies inside the three inputs;
3. the parity the caller takes, `((count + a_total + (b_total - 32 G)) >> 1) & 1`
   in wrapping 32-bit arithmetic, is the parity of the AND-popcount sum:
   by decomposing one to three complete symbolic groups into independent
   bit equalities, and for every
   group count to the kernel's 336 through a per-bit lemma (the XNOR of
   two bits is `1 - x - y + 2 x y`), the linearity of the sum and the
   arithmetic over the totals.

The interpreter treats the popcount `bmopa` applies as an uninterpreted
function, so point 1 holds for the architectural popcount and for any
function in its place. Run `python3 sme/verify/prove_kernel.py 2` for two symbolic groups. The loops are uniform in the group count. The crate tests exercise 21 and 336 groups concretely.
`--mutants` checks that four wrong kernels (a tile mixed up, a weight
slice reused, a wrong group stride, a dropped store) are each rejected.

The proof rests on this file's model of eight instruction forms, Z3 and
the two index functions transcribed from Rust. It assumes the required
streaming vector length and predicates. The Rust routines preparing keys
and reading parity values, the assembler and the actual hardware require
separate checks. Install the Python package `z3-solver` for the script.
