# F192 on Apple silicon

Run with the portable scalar and host-products output directories on
LEAN_PATH. Reuse the Apple sysroot made by the host-products check.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates /new/scratch/directory /absolute/host-products-output
```

The wrapper supplies Plain marker instances and imports unmodified copies
of the pinned sources. Charon starts from scalar multiplication and mul4
with the Apple M1 target. The check requires exact matches for the generated
Types and Funs modules. The external definitions model NEON instructions
over pairs of little-endian 64-bit words, with polynomial multiplication
using the host-products PMULL semantic definition.

RustNeon.schoolbook_eq traces all nine PMULL products to the three
unreduced words. RustNeon.reduced_eq establishes the two applications of
PMULL by 27 and XOR give the same low word as the portable reduction.
RustNeon.mul_correct proves successful execution and equality with
FlatProtocol.Algebra.mul. RustNeon.mul2_correct and RustNeon.mul4_correct
establish execution on arrays of arbitrary elements, in lane order.
RustNeon.result_eq identifies every output with the corresponding model
product.

Trust remains in the stated instruction semantics, little-endian register
layout, Aeneas translation, compiler and hardware. These theorems concern
the selected Apple scalar, pair and four-way products. They do not cover
the x86 F192 kernels, lookup tables, the enclosing loops or a linked binary.
