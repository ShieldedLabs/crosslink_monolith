# VPCLMULQDQ and AVX2 multiplication of two or four F192 elements

Run with the portable scalar and portable wide output directories on
LEAN_PATH. This uses the latter package's semantics of Array::map.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates /new/scratch/directory
```

The target is x86-64-v3 with PCLMULQDQ and VPCLMULQDQ. On the verification
host, a separate Charon extraction with target-cpu=native produced identical
Types and Funs. The wrapper includes unmodified, hash-checked copies of
the pinned files and supplies Plain marker instances. The checker starts
at mul4 and compares both generated Lean modules byte for byte.

* RustYmm.karatsuba_eq tracks all six vector products per pair and the
  three unreduced coordinates of each result.
* RustYmm.table_eq proves the generated loop constructs both copies of
  the 16-byte spill table. RustYmm.byte_eq, shuffle_eq and reduce_lanes
  relate each shuffle and shift to the portable reduction. The successful
  guards prove the loads have length 32, the selected shuffle indexes
  are less than 16 and the unused bytes are zero.
* RustYmm.mul2_correct and mul4_correct cover execution on arrays of
  arbitrary elements, in lane order, including array construction through
  Aeneas's from_fn model. RustYmm.result_eq identifies each corresponding
  product with FlatProtocol.Algebra.mul.

The external interface models this extraction's one read-only byte-slice
pointer and zero-offset, unaligned load by preserving the list of bytes.
It interprets the single transmute_copy from four vector lanes to four
little-endian words. VPCLMULQDQ uses the two lane-select bits and XOR
convolution. These semantics, the Rust-to-Lean translation, compiler,
hardware and actual memory layout remain trusted. Single F192 multiplication
through the separate 128-bit kernel and application control flow are outside
these results.
