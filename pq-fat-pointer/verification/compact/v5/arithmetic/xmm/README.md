# Single F192 multiplication on x86-64

Run after the scalar, wide and YMM packages with their output directories
on LEAN_PATH. The YMM package supplies the checked spill table, byte
lookup and arithmetic model shared by both x86 paths.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates /new/scratch/directory
```

The pinned profile is x86-64-v3 with PCLMULQDQ and VPCLMULQDQ. A second
extraction with target-cpu=native produced byte-identical Types and Funs
on the verification host. RustXmm.mul_correct proves successful execution
and FlatProtocol.Algebra.mul agreement for all represented inputs, via
the six PCLMULQDQ calls, transmute_copy in both directions, SSSE3
shuffle-based reduction and the signed-to-unsigned extraction of c2.

The model represents an XMM register by two little-endian u64 words.
The 16-byte load at offset zero uses the first half of the table.
RustXmm.table_eq connects this extracted loop to the YMM loop and the
shuffle guards prove only the specified low-nibble cases are used.
Trust remains in the read-only pointer and register semantics, source
translation, compiler, hardware and actual memory layout.
