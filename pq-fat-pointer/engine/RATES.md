# Flat and merge WHIR profiles

**Historical results.** See the [BLAKE3-only engine](BLAKE3.md) for current
full-size results, methodology and commands. The timing and proof-format
details below refer to earlier builds. The v3 parent now uses the
same selected profile as its children.

The optional `--log-inv-rate N` flag precedes `flat` or `merge`. The
caller must choose the same N from 1 through 4 when proving and verifying
the children and parent. The child profile determines the leanVM WHIR
parameter table and transcript domain. The outer execution proof uses
rate 1. The verifier takes the expected child profile from its caller.
The default remains 1 for compatibility and lower child memory usage.

The library exposes `flat::prove_at`, `flat::verify_at` and `MergePlan`.
Use `MergePlan::new(&statements, rate)` to compile the guest before proofs
arrive. Reuse it for another set of the same dimensions and arity. Call
`prove` then `verify` to self-check. For a received certificate,
`MergePlan::for_verification` also selects the original CLWHIR01 guest
when needed. Use one prover at a time per process.

## Combined small-batch comparison

These are signed BLINCS-128 votes, profile 1, at height 10. Each process
ran with an 8 GiB address-space limit on the 16-vCPU i7-13700HX Linux
KVM guest. The executable at `9860885f` is compared with independently
rebuilt releases using their own leanVM patches. All builds used Rust
1.99.1 and the engine's native CPU flags. Each pass alternated which
executable ran first. The timings include witness preparation through
proof serialization. The self-check is timed separately.

The [fresh-process comparison](../measurements/flat-combined-fresh.csv)
used 32 paired runs per size. The reference at `a1b41742` predates the
first four fused rounds and the WHIR page initialization changes.

| Signatures | Reference median | Prove median | Faster pairs | Median self-check | Proof bytes |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 42.10 ms | 37.00 ms | 29/32 | 3.655 ms | 227,880 |
| 16 | 81.20 ms | 69.25 ms | 31/32 | 4.603 ms | 229,872 |
| 32 | 124.15 ms | 99.70 ms | 32/32 | 4.383 ms | 244,328 |
| 64 | 246.75 ms | 184.65 ms | 32/32 | 5.521 ms | 260,496 |

The [resident comparison](../measurements/flat-combined-resident.csv)
used 14 paired processes per size, with five independent proofs per
process. The reference at `c958081e` already supports resident jobs,
the first four fused rounds and parallel page initialization. Warm
medians pool jobs two through five. Each peak is the median of 14
whole-process measurements. Both `peak_kib` and `process_us` repeat
on the five rows of each process.

| Signatures | Reference warm | Prove warm | Faster pairs | Reference peak | New peak |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 40.10 ms | 36.10 ms | 43/56 | 116.1 MiB | 130.9 MiB |
| 16 | 63.35 ms | 61.35 ms | 35/56 | 156.8 MiB | 184.0 MiB |
| 32 | 96.95 ms | 86.80 ms | 50/56 | 254.1 MiB | 229.4 MiB |
| 64 | 179.35 ms | 157.20 ms | 50/56 | 436.7 MiB | 373.9 MiB |

Median resident memory increased at 8 and 16 signatures. The two
larger inputs trigger the reusable BLAKE3 workspace and use less
memory. At 64 signatures the median warm BLAKE3 reduction took
59.80 ms, the WHIR commitment 37.00 ms and the WHIR opening 51.45 ms.
Setup and wiring took 3.90 and 5.30 ms. Component medians need not
sum to the median total. The 816 proofs in both comparisons were
self-checked and matched the corresponding reference bytes. Separate
checks of regenerated inputs also produced identical bytes on all
three revisions. These measurements provide no new 1,024-signature
time.

Build each reference in a separate checkout with `./setup.sh` followed
by `cargo build --release --locked`. Point `FRESH` and `RESIDENT` at
their respective binaries. To reproduce from the engine directory, run

```sh
for n in 8 16 32 64; do
  cargo run --release --locked --manifest-path ../statement/Cargo.toml \
    --example fixture -- "$n" "/tmp/flat-$n.batch" "/tmp/flat-$n.public" 10
done
./bench-sumcheck.py --reference "$FRESH" --passes 32 --resources \
  /tmp/flat-{8,16,32,64}.batch > /tmp/fresh.csv
./bench-sumcheck.py --reference "$RESIDENT" --passes 14 --jobs 5 --resources \
  /tmp/flat-{8,16,32,64}.batch > /tmp/resident.csv
```

## Small proving jobs

These are medians of seven interleaved runs per configuration under an
8 GiB address-space limit on the same 16-vCPU laptop VM. Each child
contains **eight signatures**, one at height 10 and one at height 11.
The reference is commit `023bafa2`. The script checks byte equality for the
default flat proofs and checks every merged proof in a separate process.
See the [raw measurements](../measurements/merge-rates-2x8.csv).

| Child profile | Flat per child, ms | Parent, ms | Sequential total, ms | Parent bytes | Verify, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Reference | 57.00 | 420.566 | 539.466 | 310,682 | 13.753 |
| 1 | 55.65 | 412.713 | 525.213 | 303,898 | 13.176 |
| 2 | 66.85 | 250.342 | 384.426 | 286,770 | 13.023 |
| 3 | 88.40 | 232.214 | 410.541 | 280,562 | 12.861 |
| 4 | 130.45 | 187.923 | 443.023 | 304,858 | 12.952 |

Per-child times pool both votes. The sequential total takes the median
of the two flat prove intervals plus the parent prove interval from each
trial. The parent interval includes checking the children and preparing
the witness. Timers exclude guest compilation, file I/O and self-check.
Verification starts with a compiled plan.

Profile 4 was fastest for merging existing proofs. Profile 2 minimized
sequential total time. Higher redundancy increases memory and proving
work for a child. The sweep leaves full-size proving latency and peak
memory for these profiles unmeasured. Keep profile 1 for the established
1,024-signature workload pending full-size validation.

## Saved full-size proofs

Nine alternating runs against the same saved proofs measured independent
verification with initialized guests. [Raw data](../measurements/verify-saved-1024.csv)
covers the 1,024-signature flat proof and a 529,114-byte CLWHIR01 merge
of two such votes. Median flat verification was 11.125 ms compared with
28.579 ms at the reference commit. Median legacy merge verification was
18.388 ms compared with 45.345 ms. This exercises the streamed wiring
evaluator with its destination guard. These timings exclude proof generation.

## Reproduce the rate sweep

Run in this directory. Use the optional `--reference PATH` to include a
separate build of the reference executable.

```sh
./setup.sh
cargo build --locked --release
for h in 10 11; do
  cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 8 /tmp/rec-$h.batch /tmp/rec-$h.public "$h"
done
./bench-rates.py /tmp/rec-10 /tmp/rec-11 --passes 7 > /tmp/rates.csv
```

## Packed BLAKE3 sumcheck

[Thirty alternating pairs per fixture](../measurements/sumcheck-small.csv)
compare commit `264742e0` with the new early-round lookup tables and
four-gate field operations. Each pass starts fresh processes for the
two executables, reversing their order on alternate passes. The runner
requires every proof of a given batch to match byte for byte and caps
virtual address space at 8 GiB. The proof format and verifier are unchanged.

| Signatures | BLAKE3 phase, reference | BLAKE3 phase, current | Prove, reference | Prove, current |
| ---: | ---: | ---: | ---: | ---: |
| 8 | 19.00 ms | 17.90 ms | 54.25 ms | 52.95 ms |
| 16 | 36.20 ms | 31.55 ms | 99.60 ms | 95.80 ms |

These medians describe the small fixtures. The full-size measurement in
[BENCHMARKS.md](../BENCHMARKS.md) predates this change. To repeat, supply
a reference binary built in the engine directory at that commit.

```sh
cargo build --release --locked
for n in 8 16; do
  cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- "$n" /tmp/flat-$n.batch /tmp/flat-$n.public 10
done
./bench-sumcheck.py --reference /path/to/reference /tmp/flat-8.batch /tmp/flat-16.batch
```

## Streaming BLAKE3 evaluation

[Thirty alternating pairs per fixture](../measurements/streaming-small.csv)
compare `f16a42e6` with the streaming prover on the 16-vCPU i7-13700HX KVM
guest. The runner used the default rate, a fresh process per proof and
an 8 GiB virtual address-space limit. All 180 proofs verified and matched
the reference bytes for their fixture. These are medians. The prove
column includes witness preparation and excludes verification.

| Signatures | BLAKE3 phase, reference | BLAKE3 phase, streaming | Prove, reference | Prove, streaming | Reduction in proving time |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 17.40 ms | 13.60 ms | 53.15 ms | 49.10 ms | 7.6% |
| 16 | 29.70 ms | 25.55 ms | 90.05 ms | 85.40 ms | 5.2% |
| 32 | 54.10 ms | 46.05 ms | 143.60 ms | 135.65 ms | 5.5% |

Switching to field rows at round eight trades memory for fewer packed
lookups. For 574,464 calls, the first dense buffer holds 2,244 rows of
11,905 field elements at 24 bytes each, or about 611 MiB compared with
153 MiB after ten rounds. This build released the packed planes before
allocating those rows. It also avoided copying about 79 MiB of signature
calls into a contiguous vector. These are buffer sizes. See the subsequent [full-size runs](../BENCHMARKS.md) for measured peak RSS and latency.

To reproduce, build both binaries in their respective engine directories
using the same compiler and native CPU flags. Supply the reference build
from `f16a42e6`.

```sh
cargo build --release --locked
for n in 8 16 32; do
  cargo run --release --locked --manifest-path ../statement/Cargo.toml --example fixture -- "$n" /tmp/flat-$n.batch /tmp/flat-$n.public 10
done
./bench-sumcheck.py --reference /path/to/reference --passes 30 /tmp/flat-8.batch /tmp/flat-16.batch /tmp/flat-32.batch
```

## Parallel folding and WHIR scheduling

Each comparison below uses the release build of `89ad7712` that produced
the [full-size measurement](../BENCHMARKS.md) as its reference. The
16-vCPU i7-13700HX KVM guest ran 30 alternating pairs per row, each in
fresh processes with an 8 GiB virtual address-space limit. The times
are medians from witness preparation through proof serialization. All
360 proofs passed the self-check and matched the reference bytes for
their input and profile.

| Signatures | Log inverse rate | Reference | Updated | Time saved | Faster pairs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 1 | 48.25 ms | 43.60 ms | 9.6% | 25/30 |
| 16 | 1 | 86.25 ms | 78.95 ms | 8.5% | 27/30 |
| 32 | 1 | 131.70 ms | 120.75 ms | 8.3% | 28/30 |
| 32 | 2 | 172.40 ms | 168.80 ms | 2.1% | 20/30 |
| 32 | 3 | 235.55 ms | 228.40 ms | 3.0% | 20/30 |
| 32 | 4 | 379.90 ms | 382.35 ms | −0.6% | 15/30 |

The [default profile](../measurements/whir-small.csv) benefited most.
At 32 signatures the median BLAKE3 phase fell from 45.30 to 43.00 ms,
wiring from 7.35 to 5.10 ms, and opening from 35.65 to 30.10 ms.
The [other profiles](../measurements/whir-32-profiles.csv) showed
smaller gains or a tie in paired wins. Profile 4 had a slightly higher
median. The reference and updated executables use the same verifier,
transcript, query counts and rate for each comparison.

The prover shares low selector weights across tiles, folds 256 calls
at a time with leanVM's bit kernels, and reuses the high half of the
wiring weights for the folded I/O table. The [x86-64 patch](whir.patch)
gives each worker more transform blocks when cosets alone cannot
supply more than one per worker. It also finishes base codewords up
to 256 MiB in the existing retained buffer. Larger domains use the
usual policy. The full-size default codeword exceeds this cutoff, so
these results do not establish a new 1,024-signature time.

To reproduce, use the fixture loop above and build the reference in
a separate checkout of `89ad7712`. Supply its executable as `REF`.

```sh
./setup.sh
cargo build --release --locked
./bench-sumcheck.py --reference "$REF" --passes 30 /tmp/flat-{8,16,32}.batch
for rate in 2 3 4; do
  ./bench-sumcheck.py --reference "$REF" --passes 30 --log-inv-rate "$rate" /tmp/flat-32.batch
done
```

## Allocating large witness buffers

A 1,024-signature witness occupies 113,246,208 eight-byte words (864 MiB).
For allocations of at least 32 MiB the prover requests a zeroed integer
vector, then wraps the elements as `F64`. This lets the allocator return
zeroed pages directly. The inactive rows in all three strips must still
be zero. Smaller stacks use the original initialization.

[Twenty alternating pairs per fixture](../measurements/stack-small.csv)
compare this change alone with `ab36eec3`. These fixtures exercise the
new path at the default profile and the same 8 GiB process limit. The
original verifier and output bytes are unchanged.

| Signatures | Stack | Preparation, reference | Preparation, updated | Prove, reference | Prove, updated |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 48 | 42 MiB | 12.80 ms | 11.45 ms | 193.05 ms | 190.65 ms |
| 64 | 54 MiB | 16.60 ms | 13.90 ms | 230.50 ms | 226.05 ms |

Preparation improved in 19 of 20 and 17 of 20 pairs respectively. The
end-to-end difference was smaller, with 14 and 11 paired wins. All 80
proofs verified and matched the corresponding reference. To reproduce,
use the fixture loop above with 48 and 64, then run

```sh
./bench-sumcheck.py --reference "$REF" --passes 20 /tmp/flat-{48,64}.batch
```

## Large wiring table

The same 32 MiB cutoff now applies to the wiring table. The table has
one 18-element field row per padded call. Its high half holds the
folded I/O rows as soon as its weights have been consumed. At 574,464
active calls, padding to 1,048,576 rows makes this a 432 MiB allocation.

An [isolated measurement](../measurements/wiring-allocation-synthetic.csv)
compared the table allocation with `60909a90`. It timed `links::prove`
and `packing::points` in 16 pairs of fresh processes per size, with
randomized order. The transcript started from the height-10 eight-signer
fixture. The harness repeated those eight paths and used synthetic I/O
word `(64 * row + column + 1) * 0x243f6a8885a308d3` modulo 2^64, with
zero padding. Both builds emitted identical wiring messages at all
five sizes. At 574,464 active rows the median including packing was
182.264 ms compared with 232.329 ms. This measures the wiring code
on artificial data. No signature proof was generated by this test.

## Combined flat prover measurements

The [combined comparison](../measurements/flat-fused-small.csv) uses
`89ad7712`, the build timed on 1,024 signatures, as the reference. Both
executables ran at profile 1 under an 8 GiB address-space limit. The
benchmark alternated their order for 30 pairs of fresh processes per
fixture. All 240 proofs passed verification and matched the corresponding
reference bytes. The updated build took less time in 115 of the 120 pairs.

| Signatures | Reference median | Updated median | Time saved | Faster pairs |
| ---: | ---: | ---: | ---: | ---: |
| 8 | 50.95 ms | 47.00 ms | 7.8% | 27/30 |
| 16 | 90.25 ms | 80.75 ms | 10.5% | 30/30 |
| 32 | 137.10 ms | 124.80 ms | 9.0% | 30/30 |
| 64 | 241.80 ms | 228.35 ms | 5.6% | 28/30 |

These are prover times for complete flat proofs including preparation
and serialization, excluding the self-check and file I/O. The 64-signer
case uses the larger witness allocation. All four cases use the smaller
wiring allocation. This run leaves full-size latency and peak RSS after
optimization unmeasured.

To reproduce in the engine directory with the `89ad7712` binary at `REF`,
run the following after setup and the release build.

```sh
for n in 8 16 32 64; do
  cargo run --release --locked --manifest-path ../statement/Cargo.toml --example fixture -- "$n" /tmp/flat-$n.batch /tmp/flat-$n.public 10
done
./bench-sumcheck.py --reference "$REF" --passes 30 /tmp/flat-{8,16,32,64}.batch
```

## WHIR memory access on Linux

On x86-64 Linux the [codeword patch](whir-prefault.patch) writes one
word per 2 MiB region in parallel for allocations of at least 4 MiB.
The allocator requests transparent huge pages. Without this pass,
workers writing different stripes of the transform can fault on the same
page at once. The transform still initializes every word. The optimization
does not depend on the OS granting huge pages for correctness.

[Eight alternating pairs of processes](../measurements/whir-geometry.csv)
compared the previous WHIR implementation at `a1b41742` with this patch.
Each process ran four identical synthetic jobs, with the 8 GiB address-space
limit. The host was the 16-vCPU i7-13700HX Linux VM. Every opening verified,
and all 64 WHIR transcripts matched byte for byte. Median peak RSS was
about 2.86 GiB per process for both builds.

| WHIR job | Samples per build | Reference median | Updated median |
| --- | ---: | ---: | ---: |
| First in process | 8 | 1,468.56 ms | 1,137.53 ms |
| Later in process | 24 | 1,014.31 ms | 1,015.99 ms |

The [standalone benchmark](examples/whir_geometry.rs) uses 54 lanes of
2²¹ pseudorandom field words, for 864 MiB before encoding, and the default
rate. It opens nine aligned 2²²-word blocks at a common point, one
out-of-domain sample and one ring-switched claim. Fixing the upper
coordinates of that last claim to zero lets the harness prepare the 64
slices directly from 8,192 words. Timings cover commitment, OOD sampling,
opening and serialization. Witness generation, initial claim construction
and verification are separate. The 305,960 bytes are a benchmark
transcript. This run includes no BLINCS signatures or quorum checks and
cannot determine the new full-size proof time or memory peak.

To repeat with the old codeword allocation, copy the example from
`c958081e` into a separate `a1b41742` checkout and build it there after
setup. Use its executable for `REF_GEOMETRY` and run the commands below
at `c958081e`. This uses the same source and allocator settings.

```sh
./setup.sh
cargo build --release --locked --example whir_geometry
./bench-geometry.py --reference "$REF_GEOMETRY" --passes 8 --repetitions 4 > /tmp/whir-geometry.csv
```

## Combined measurements after fusing the first four rounds

The [paired run](../measurements/flat-prefault-small.csv) compares
`a1b41742` with `c958081e` on the same laptop VM, using profile 1.
The latter build included three changes.

* The BLAKE3 circuit accumulates two rounds of histograms while producing
  the bit planes. Two more rounds share a scan of each 16-call group.
  Only terms independent of the next challenge move before it.
* On x86-64 Linux, the witness and wiring tables use parallel first
  writes for allocations from 4 through 256 MiB. Larger tables still
  request zeroed pages directly. The WHIR codeword uses the separate
  policy measured above.
* For the wiring opening, the prover accumulates unreduced products
  for the last 14 words of each row and uses leanVM's eight-weight dot
  product for the 32-word claims.

There were 30 alternating pairs of fresh processes per input. The
updated build was faster in 117 of 120 pairs. All 240 proofs verified
and matched their corresponding reference byte for byte.

| Signatures | Reference prove | Updated prove | Time saved | Faster pairs | Updated wall |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 44.55 ms | 40.35 ms | 9.4% | 27/30 | 48.9 ms |
| 16 | 82.70 ms | 73.05 ms | 11.7% | 30/30 | 82.8 ms |
| 32 | 126.35 ms | 111.15 ms | 12.0% | 30/30 | 123.2 ms |
| 64 | 228.60 ms | 201.75 ms | 11.7% | 30/30 | 218.1 ms |

The [resident run](../measurements/flat-resident-small.csv) used 12
processes per input, each proving that input five times. Each process
built five independent transcripts and self-verified all of them. The
first column of times uses 12 samples and the later column pools 48.
The peak RSS column is the median of the 12 process peaks.

| Signatures | First prove | Later prove | Later self-check | Proof bytes | Peak RSS |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 42.05 ms | 34.40 ms | 3.735 ms | 227,880 | 116 MiB |
| 16 | 74.45 ms | 65.70 ms | 4.288 ms | 229,872 | 157 MiB |
| 32 | 116.15 ms | 98.25 ms | 4.433 ms | 244,328 | 254 MiB |
| 64 | 204.55 ms | 174.65 ms | 5.054 ms | 260,496 | 433 MiB |

All times are medians. Proving includes preparation and serialization.
Wall time includes process startup, file I/O, verification and the GNU
time wrapper. With `--resources` the CSV repeats the **whole process**
duration and peak RSS for every job in that process. Both experiments
used the 8 GiB address-space limit. Neither generated a 1,024-signature
proof. The full-size signature measurements in
[BENCHMARKS.md](../BENCHMARKS.md) still refer to the older executable.

Use the height-10 fixtures from the combined comparison above. Set `REF` to the
release engine binary built at `a1b41742` with its own patches.

```sh
./setup.sh
cargo build --release --locked
./bench-sumcheck.py --reference "$REF" --passes 30 --resources /tmp/flat-{8,16,32,64}.batch
./bench-sumcheck.py --jobs 5 --passes 12 --resources /tmp/flat-{8,16,32,64}.batch
```

## Reusing the packed BLAKE3 allocation

For 574,464 compression calls the prover needs 8,976 packed planes
(1,472.63 MiB) through round eight. It then needs 2,244 dense rows
(611.45 MiB). The dense rows can overwrite the same allocation once
the last packed read finishes. The process no longer relies on jemalloc
returning thousands of freed buffers to the OS before allocating the
field rows. At fewer than 256 planes, workers still allocate individual
rows. With 561 calls per signature the switch occurs at 30 signatures.

The [live commitment test](../measurements/trace-resident.csv) ran six
alternating pairs of processes with three jobs each on the same VM under
the 8 GiB address-space limit. Median peak RSS fell from **5.35 GiB to
4.24 GiB** and was lower in every pair. The peak is for the entire
process. The timing variation between runs was large enough that the
memory saving is the more reliable result.

| Synthetic operation | Jobs per build | `c958081e` median | Shared buffer median |
| --- | ---: | ---: | ---: |
| First BLAKE3 reduction | 6 | 997.71 ms | 988.17 ms |
| Later BLAKE3 reductions | 12 | 1,057.76 ms | 993.90 ms |
| First commit, reduction and opening | 6 | 2,143.04 ms | 2,082.65 ms |
| Later commits, reductions and openings | 12 | 2,144.38 ms | 1,977.90 ms |

The [example](examples/whir_geometry.rs) generates independent synthetic
compression inputs and writes their valid witness rows to the three
strips. It holds the WHIR commitment live during the BLAKE3 reduction.
It checks the final gate equation with the active-row weight, records
the block and final evaluations for comparison, and separately verifies
the WHIR opening. The transcripts are independent. Every job matched
the reference in both outputs, a 305,480-byte WHIR transcript and
2,858,400 bytes of diagnostic data.

`trace_us` includes the gate check and recording evaluations.
`total_us` adds commitment and opening. Witness construction, initial
point claims and WHIR verification are outside this timer. The exercise
omits signatures, quorum checks and the binding between the two
reductions. It cannot determine a full proof time, size or memory peak.

[Twenty pairs of fresh processes per input](../measurements/flat-reuse-small.csv)
also checked actual signature proofs against `c958081e`. All 160 proofs
verified and matched byte for byte. The measurements show a small cost
at 8 and 16 signatures. At 64 signatures, median peak RSS dropped from
393 to 372 MiB.

| Signatures | Reference prove | Updated prove | Faster pairs |
| ---: | ---: | ---: | ---: |
| 8 | 41.45 ms | 42.80 ms | 9/20 |
| 16 | 76.45 ms | 78.40 ms | 10/20 |
| 32 | 113.90 ms | 112.20 ms | 13/20 |
| 64 | 201.85 ms | 198.20 ms | 14/20 |

To reproduce, copy the updated example into a separate `c958081e`
checkout, run setup and build the example there. Use that executable
as `REF_GEOMETRY` in the checkout with buffer reuse. Use the engine
from the same reference revision for `REF`.

```sh
./setup.sh
cargo build --release --locked --bins --example whir_geometry
./bench-geometry.py --with-trace --reference "$REF_GEOMETRY" --passes 6 --repetitions 3
./bench-sumcheck.py --resources --reference "$REF" --passes 20 /tmp/flat-{8,16,32,64}.batch
```

## Weighted byte lookups

The [paired measurements](../measurements/flat-weighted-small.csv) use
`fe43d718` as the reference. For differences of 16 and 32 calls the
updated prover multiplies the left operand by the gate weight. It
groups these products by each byte of the right operand, then uses
one table dot product per byte position. For a stripe of 10,752 gates
this takes 10,752 field products and 512 or 1,024 unreduced products
in place of 10,752 of each. [The Lean identity](../formal/Buckets.lean)
accounts for repeated keys, arbitrary gate weights and multiple byte
positions. The prover also specializes the 64- and 128-call loops.

On x86-64 with AVX2 a 32-byte bucket holds the three field coefficients
and a copy of the third. This lets the compiler update the bucket with
a single vector XOR. The extra word stays local to the histogram.
Other targets use the ordinary three coefficients.

Each row uses 30 alternating pairs of fresh processes, profile 1 and
the 8 GiB limit. All 240 proofs verified and matched byte for byte.
The hash phase was faster in 99 pairs, tied in one and slower in 20.
Complete proving was faster in 79 of 120 pairs. The machine was slower
during this series than during the preceding one. Compare the two
builds within the same series.

| Signatures | Reference hash | Updated hash | Reference prove | Updated prove | Paired time saved | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 17.35 ms | 16.40 ms | 53.20 ms | 52.90 ms | −0.10 ms | 15/30 |
| 16 | 30.35 ms | 28.00 ms | 95.25 ms | 95.85 ms | 1.80 ms | 20/30 |
| 32 | 52.65 ms | 48.45 ms | 139.85 ms | 142.40 ms | 3.85 ms | 21/30 |
| 64 | 88.30 ms | 80.65 ms | 240.40 ms | 233.45 ms | 7.30 ms | 23/30 |

Hash and prove columns are medians for each build. Paired time saved
is the median of reference minus updated proving time within each pair.
The two calculations can give different signs when host load varies.

The [synthetic comparison](../measurements/trace-weighted.csv) kept the
commitment live across the same 574,464 compressions as above. The
updated reduction was faster in 17 of 18 pairs. Median peak RSS was
4.24 GiB for both builds. All WHIR transcripts and diagnostic outputs
matched the corresponding reference data exactly.

| Synthetic operation | Jobs per build | `fe43d718` median | Weighted byte median |
| --- | ---: | ---: | ---: |
| First BLAKE3 reduction | 6 | 1,143.61 ms | 1,088.71 ms |
| Later BLAKE3 reductions | 12 | 1,183.03 ms | 1,088.01 ms |
| First commit, reduction and opening | 6 | 2,424.59 ms | 2,347.78 ms |
| Later commits, reductions and openings | 12 | 2,320.92 ms | 2,224.97 ms |

To reproduce, use the same commands as in the previous section with
both references built at `fe43d718` and `--passes 30` for
`bench-sumcheck.py`. Keep the six passes for `bench-geometry.py`.

## Reusing lane evaluations

The [lane patch](whir-lanes.patch) reuses the BLAKE3 bit slices, the
wiring point and the out-of-domain sample during the first six WHIR
rounds. The [layout](FLAT.md#reusing-lane-evaluations) makes each
projection a table with one row per committed lane. The prover checks
that the high-coordinate combination of each column agrees with the
corresponding claim. The proof format, transcript order and verifier
are unchanged.

The [signature run](../measurements/flat-lanes-small.csv) used 30
alternating pairs of fresh processes for each height-10 fixture,
comparing against `15d8390b`. Both builds used profile 1 with an 8 GiB
address-space limit. All 240 self-verified proofs matched their
corresponding reference bytes. At eight signatures a block spans four
lanes. Saving that many rows cost more than reuse saved in the pilot,
so the prover uses the ordinary projection for this case.

| Signatures | Reference open | Updated open | Reference prove | Updated prove | Paired time saved | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 12.30 ms | 12.35 ms | 37.65 ms | 37.45 ms | −0.15 ms | 13/30 |
| 16 | 26.50 ms | 25.10 ms | 70.30 ms | 69.35 ms | 1.70 ms | 16/30 |
| 32 | 30.40 ms | 28.55 ms | 101.85 ms | 101.00 ms | 1.30 ms | 20/30 |
| 64 | 58.75 ms | 53.90 ms | 184.05 ms | 183.20 ms | 2.15 ms | 19/30 |

Columns are medians. Paired savings use the time difference within
each pair. Opening was faster in 70 of 90 pairs on the three sizes
that used the cache. At 64 signatures, median wiring time increased
from 7.55 ms to 9.20 ms because the prover also evaluates the wiring
point on the second and third strips. Total proving includes that cost.

The [synthetic comparison](../measurements/trace-lanes.csv) uses one
binary and the same 574,464 independent compression witnesses in each
mode. The ring claim uses all 27 coordinates. Its 15 low call
coordinates come from the BLAKE3 reduction. Both paths save the same
18 rows and the same final evaluation. The direct path recomputes
the WHIR projection from the witness. The other uses the saved
evaluations. The synthetic verifier takes the shared call coordinates
as inputs and checks the WHIR transcript. The BLAKE3 gate check is
separate. These timings exclude witness generation, signatures, quorum
checks and verification. They cannot establish the time for a full
1,024-signature proof.

| Synthetic operation | Jobs per path | Direct median | Reuse median |
| --- | ---: | ---: | ---: |
| First opening | 8 | 490.42 ms | 467.53 ms |
| Later openings | 16 | 488.96 ms | 458.85 ms |
| First commit, reduction and opening | 8 | 2,056.24 ms | 2,037.76 ms |
| Later commits, reductions and openings | 16 | 1,969.22 ms | 1,931.24 ms |

Here opening includes computing the wire claims in both modes. It
was faster in 23 of 24 pairs. The combined timer was faster in 20.
All 48 WHIR transcripts verified and were identical at 303,688 bytes.
All BLAKE3 diagnostics matched. Median process peak RSS was 4.25 GiB
on both paths. The host was the same 16-vCPU i7-13700HX VM.

Build the reference in its own checkout using its own setup script.
Use its release engine as `REF`. The synthetic comparison exercises
both paths of the new example.

```sh
./setup.sh
cargo build --release --locked --bins --example whir_geometry
./bench-sumcheck.py --reference "$REF" --passes 30 --resources /tmp/flat-{8,16,32,64}.batch
./bench-geometry.py --compare-lanes --passes 8 --repetitions 3
```

## Reusing BLAKE3 storage across jobs

The [signature comparison](../measurements/flat-workspace-small.csv)
used 18 pairs of processes per size, alternating which build ran
first. Each process produced five independent proofs of a height-10
fixture. Profile 1, the 16-vCPU VM and the 8 GiB address-space limit
were the same on both paths. The reference was `05ffc7a5`. All 360
proofs verified and matched the corresponding reference bytes.

| Signatures | Job | Reference hash | Reused hash | Reference prove | Reused prove | Faster proofs |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 32 | First | 40.10 ms | 39.85 ms | 107.15 ms | 105.35 ms | 8/18 |
| 32 | Later | 37.50 ms | 34.90 ms | 93.60 ms | 89.40 ms | 52/72 |
| 64 | First | 67.25 ms | 69.15 ms | 189.85 ms | 192.20 ms | 10/18 |
| 64 | Later | 64.70 ms | 61.85 ms | 167.10 ms | 165.55 ms | 37/72 |

These are medians. The first job allocates on both paths. The hash
phase improved in 108 of 144 later pairs. At 64 signatures, the
median paired gain in total proof time was only 0.25 ms. Median peak
RSS increased from 227 to 241 MiB at 32 signatures and from 371 to
399 MiB at 64.

The [synthetic test](../measurements/trace-workspace.csv) ran two
modes of the same binary with the full-point opening and the same
574,464 independent compression calls as the lane comparison. It
compares releasing the BLAKE3 workspace after each reduction with
keeping it for the next job. All 48 WHIR transcripts verified and
matched at 303,688 bytes. All reduction diagnostics matched.

| Synthetic operation | Pairs | Released median | Retained median | Faster with retention |
| --- | ---: | ---: | ---: | ---: |
| First reduction | 8 | 940.84 ms | 932.53 ms | 4/8 |
| Later reductions | 16 | 924.72 ms | 873.98 ms | 16/16 |
| First commit, reduction and opening | 8 | 2,054.90 ms | 2,049.56 ms | 3/8 |
| Later commits, reductions and openings | 16 | 1,912.19 ms | 1,885.42 ms | 14/16 |

Retaining the buffer increased median peak RSS from 4.25 to 4.35 GiB.
The synthetic timings exclude signature work, witness generation,
wiring, quorum and verification. A one-shot proof releases the
workspace immediately after the BLAKE3 reduction.

```sh
./bench-sumcheck.py --reference "$REF" --passes 18 --jobs 5 --resources /tmp/flat-{32,64}.batch
./bench-geometry.py --compare-workspace --passes 8 --repetitions 3
```

## Grouped wiring and shared word evaluations

The [wiring table](src/flat/wiring.rs) stores nine weights and nine
values per active call. At 574,464 active calls the allocation is
248,168,448 bytes (236.67 MiB). The padded table at `972b187c` used
432 MiB. This is a buffer size calculation. The whole prover has
other allocations that peak at different times.

The [small proof run](../measurements/flat-grouped-small.csv) compares
against `972b187c` in 32 alternating pairs of fresh processes for each
height-10 fixture. The wiring timer includes the sumcheck, evaluating
the 32 terminal words and preparing the WHIR point claims. Each of
the 256 profile-1 proofs verified and matched its reference bytes.
The host and 8 GiB address-space limit are unchanged.

| Signatures | Reference wiring | Grouped wiring | Faster wiring | Reference prove | Grouped prove | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 1.05 ms | 0.70 ms | 30/32 | 37.15 ms | 38.15 ms | 13/32 |
| 16 | 3.40 ms | 2.40 ms | 31/32 | 67.15 ms | 66.80 ms | 16/32 |
| 32 | 4.35 ms | 2.90 ms | 31/32 | 100.45 ms | 97.10 ms | 23/32 |
| 64 | 9.65 ms | 6.25 ms | 30/32 | 181.40 ms | 176.35 ms | 20/32 |

Timings are medians. Wiring improved in 122 of 128 pairs with one tie.
Total proving time improved in 72 pairs with one tie. At eight
signatures the wiring saving was smaller than the variation in the
other phases. These runs do not measure full-size proving latency.

```sh
./bench-sumcheck.py --reference "$REF" --passes 32 --resources /tmp/flat-{8,16,32,64}.batch
```

## Smaller BLAKE3 lookup tables

The first two rounds share 16 histograms of 32 buckets instead of
four of 256 and eight of 64. On AVX2 the bucket storage falls from
48 to 16 KiB. Grouping unordered nonzero nibble pairs halves the
bucket space in rounds three and four from 40 to 20 KiB.

The [small proof run](../measurements/flat-tables-small.csv)
used the same 32-pair procedure with `299ebe36` as reference.
All 256 proofs verified with identical bytes for a given fixture.

| Signatures | Reference hash | Compact hash | Reference prove | Compact prove | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 12.40 ms | 12.35 ms | 38.90 ms | 39.65 ms | 12/32 |
| 16 | 23.55 ms | 23.50 ms | 70.70 ms | 70.20 ms | 18/32 |
| 32 | 38.90 ms | 39.15 ms | 100.95 ms | 100.90 ms | 15/32 |
| 64 | 67.75 ms | 66.55 ms | 184.85 ms | 182.80 ms | 23/32 |

The effect on small proofs was mixed. The [synthetic comparison](../measurements/trace-tables.csv)
at 574,464 independent BLAKE3 calls showed a more consistent effect.
Both builds reused lane projections and released the BLAKE3 workspace
between jobs. The reference and current modes each ran in eight fresh
processes, three jobs per process, alternating order by pair.

| Synthetic operation | Reference median | Compact median | Faster with compact tables |
| --- | ---: | ---: | ---: |
| First reduction | 950.04 ms | 925.39 ms | 6/8 |
| Later reductions | 952.84 ms | 918.42 ms | 15/16 |
| First commit, reduction and opening | 2,081.08 ms | 2,052.94 ms | 6/8 |
| Later commits, reductions and openings | 1,970.65 ms | 1,946.22 ms | 12/16 |

All 48 WHIR proofs verified at 303,688 bytes and matched along with
their reduction diagnostics. Median process peak RSS was 4.25 GiB
for both builds. The synthetic times exclude witness generation, the
wiring sumcheck, signature and stake checks, and verification.

```sh
./bench-sumcheck.py --reference "$REF" --passes 32 --resources /tmp/flat-{8,16,32,64}.batch
./bench-geometry.py --reuse-lanes --reference "$REF_GEOMETRY" --passes 8 --repetitions 3
```

## Folding columns of 64 gates

For rounds seven and eight, the prover can evaluate the input differences
in parallel across 64 gates. The optimized path uses leanVM's `BitFold`
on x86-64 with AVX2 and GFNI. The comparison uses the same commands and
fixtures as the compact table experiment, with `c54dba58` as reference.

| Signatures | Reference hash | Tiled hash | Reference prove | Tiled prove | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 12.90 ms | 12.75 ms | 40.20 ms | 39.55 ms | 16/32 |
| 16 | 24.55 ms | 22.80 ms | 73.10 ms | 70.40 ms | 22/32 |
| 32 | 40.00 ms | 38.65 ms | 104.00 ms | 102.70 ms | 19/32 |
| 64 | 68.55 ms | 67.85 ms | 191.40 ms | 189.05 ms | 18/32 |

In the [paired small runs](../measurements/flat-gates-small.csv), the
BLAKE3 reduction was faster in 84 of 128 pairs and tied in five. Proving
was faster in 75 pairs and tied in one. All 256 proofs verified, with
identical bytes for each fixture.

| Synthetic operation | Reference median | Tiled median | Faster with tiles |
| --- | ---: | ---: | ---: |
| First reduction | 939.05 ms | 937.95 ms | 4/8 |
| Later reductions | 949.42 ms | 916.18 ms | 11/16 |
| First commit, reduction and opening | 2,060.43 ms | 2,102.26 ms | 3/8 |
| Later commits, reductions and openings | 1,976.69 ms | 1,939.17 ms | 11/16 |

The [574,464-call synthetic runs](../measurements/trace-gates.csv) show
a benefit on later reductions. The median first job was slower, with
little change in its reduction. Both builds had 4.25 GiB median peak
RSS. All 48 WHIR proofs verified at 303,688 bytes and matched along
with their reduction diagnostics. These timings exclude the application
work and verification described above.

## Filling the witness in groups of eight

The flat prover now records the compression inputs and outputs directly.
It generates eight traces together and writes complete 64-word rows
into all three strips. This removes the need to clear the whole stack
before filling it. It retains the earlier first-touch pass on medium
buffers and still explicitly initializes every padded lane.

The [fresh run](../measurements/flat-witness-small.csv) compares 32
alternating pairs per size against `f5fb40ac` with the same 8 GiB
address-space limit. Median times include the full statement checks
and exclude the independent verification printed by the prover.

| Signatures | Reference prep | New prep | Reference prove | New prove | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 4.30 ms | 3.95 ms | 49.55 ms | 49.15 ms | 16/32 |
| 16 | 5.30 ms | 5.25 ms | 84.90 ms | 85.35 ms | 13/32 |
| 32 | 6.60 ms | 6.60 ms | 107.85 ms | 108.40 ms | 21/32 |
| 64 | 10.20 ms | 9.55 ms | 190.95 ms | 187.30 ms | 22/32 |

In the [repeated run](../measurements/flat-witness-jobs.csv), each
build processed six jobs per process, 14 process pairs per size.
These medians cover jobs two through six.

| Signatures | Reference prep | New prep | Reference prove | New prove | Faster proofs |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 8 | 1.60 ms | 0.90 ms | 33.10 ms | 33.10 ms | 37/70 |
| 16 | 2.20 ms | 1.30 ms | 62.25 ms | 62.35 ms | 35/70 |
| 32 | 4.00 ms | 2.00 ms | 89.35 ms | 86.30 ms | 51/70 |
| 64 | 7.65 ms | 3.85 ms | 167.30 ms | 161.20 ms | 49/70 |

Repeated preparation was faster in 267 of 280 pairs. Total time improved
most at 32 and 64 signatures. The median process peak at 64 signatures
was 387.37 MiB for the reference and 387.43 MiB for the new code.
All 928 proofs verified and matched byte for byte for each input.

```sh
./bench-sumcheck.py --reference "$REF" --passes 32 --resources /tmp/flat-{8,16,32,64}.batch
./bench-sumcheck.py --reference "$REF" --passes 14 --jobs 6 --resources /tmp/flat-{8,16,32,64}.batch
cargo test --release --locked --manifest-path ../lean/Cargo.toml --lib flat_calls_match_guest_lookups -- --ignored
```

## Reusing the reduction buffer for wiring

After extracting the BLAKE3 claims, the prover lends the same allocation
to the wiring sumcheck. This avoids another 236.67 MiB allocation for
574,464 active rows. One signature at a time, a worker accumulates only
the four output weights in a local array and then overwrites every
weight and value in the shared buffer. The normalized fold skips writing
a lower row when its partner is absent, except at challenge one.

The reference for these comparisons is `9d919753`. The [fresh runs](../measurements/flat-scaled-small.csv)
use 32 alternating pairs per size. The [repeated runs](../measurements/flat-scaled-jobs.csv)
use 14 process pairs with five jobs per process. Warm medians use jobs
two through five.

| Jobs | Signatures | Reference wiring | New wiring | Reference prove | New prove | Faster proofs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Fresh | 8 | 0.80 ms | 0.75 ms | 43.25 ms | 43.75 ms | 16/32 |
| Fresh | 16 | 3.15 ms | 2.80 ms | 88.70 ms | 89.25 ms | 17/32 |
| Fresh | 32 | 3.70 ms | 3.15 ms | 120.15 ms | 123.35 ms | 15/32 |
| Fresh | 64 | 7.05 ms | 6.10 ms | 220.55 ms | 216.85 ms | 19/32 |
| Warm | 8 | 1.00 ms | 0.80 ms | 39.45 ms | 36.85 ms | 37/56 |
| Warm | 16 | 2.00 ms | 1.80 ms | 66.85 ms | 64.65 ms | 35/56 |
| Warm | 32 | 3.45 ms | 2.60 ms | 91.85 ms | 90.70 ms | 35/56 |
| Warm | 64 | 6.85 ms | 5.30 ms | 173.30 ms | 169.95 ms | 35/56 |

Wiring was faster in 85 of 128 fresh pairs and 174 of 224 warm pairs.
Total fresh proving time varied more than the wiring savings at smaller
sizes. At 64 signatures median peak RSS for the repeated processes
fell from 387.48 MiB to 371.31 MiB. All 816 proofs verified with
identical bytes for a given input.

```sh
./bench-sumcheck.py --reference "$REF" --passes 32 --resources /tmp/flat-{8,16,32,64}.batch
./bench-sumcheck.py --reference "$REF" --passes 14 --jobs 5 --resources /tmp/flat-{8,16,32,64}.batch
```

## Combining the field fold and the next gate evaluation

After the first eight rounds, workers now compute the next gate
products as soon as they have folded the two input pairs. The
reference at `0206bba0` completes the entire fold before evaluating
any gates. `dense_step_matches_separate_fold_and_gate_evaluation`
checks intermediate rows and products including odd row counts,
absent siblings and challenges zero and one.

The [small runs](../measurements/flat-dense-small.csv) use 32 fresh
pairs at each of 8, 16, 32 and 64 signatures. BLAKE3 was faster in
69 of 128 pairs, with three ties. The total proof was faster in 61
pairs. These results show no consistent advantage on small batches.
All 256 proofs verified and matched byte for byte for each input.

The [large synthetic runs](../measurements/trace-dense.csv) use
574,464 independent compression calls while a WHIR commitment is live.
Eight alternating process pairs each ran three iterations with lane
reuse. Warm medians use iterations two and three. The combined time
covers only the commitment, reduction and opening. No signatures,
roster or wiring proofs are included.

| Iterations | Reference reduction | New reduction | Faster reductions | Reference combined | New combined | Faster combined |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 980.18 ms | 905.59 ms | 5/8 | 2,191.45 ms | 2,069.87 ms | 5/8 |
| Warm | 932.10 ms | 891.52 ms | 13/16 | 1,957.85 ms | 1,932.83 ms | 11/16 |

Median peak RSS was 4.25 GiB in both builds. WHIR proofs verified,
and both the opening bytes and reduction diagnostics agreed.

```sh
./bench-sumcheck.py --reference "$REF" --passes 32 --resources /tmp/flat-{8,16,32,64}.batch
./bench-geometry.py --reuse-lanes --reference "$REF_GEOMETRY" --passes 8 --repetitions 3
```

## Reading row differences on demand

The first field round builds and evaluates pairs together. Later rounds
fold the pairs and use the same circuit. The circuit now obtains each
difference directly from the two source coordinates. This avoids
materializing 11,905 field elements per pair. The reference is
`82520144`, with the same challenges, opening points and gates.

The [small comparison](../measurements/flat-lazy-small.csv) ran 32
fresh process pairs at each of 8, 16, 32 and 64 signatures. The
BLAKE3 stage won 74 of 128 comparisons with two ties. At 64 signatures
the median fell from 65.65 to 64.70 ms. End-to-end wins were mixed at
62 of 128 with one tie. All 256 proofs verified and matched the
corresponding reference proof byte for byte.

The [synthetic comparison](../measurements/trace-lazy.csv) used the same
commands as the preceding section, with 574,464 independent compression
calls and no signatures. Warm medians pool iterations two and three
of each process. The combined measurement omits the vote, roster,
signature preparation and wiring. It includes the WHIR commitment,
the BLAKE3 reduction and the WHIR opening.

| Iterations | Reference reduction | New reduction | Faster reductions | Reference combined | New combined | Faster combined |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 952.05 ms | 906.35 ms | 5/8 | 2,143.77 ms | 2,075.25 ms | 5/8 |
| Warm | 929.52 ms | 908.73 ms | 10/16 | 2,037.97 ms | 1,982.52 ms | 11/16 |

Both builds used a median peak RSS of 4.25 GiB. The commitment and
opening times also varied between runs, so the reduction time is the
more specific measure of this change. Every WHIR proof verified, and
both the opening bytes and reduction diagnostics matched.
