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
