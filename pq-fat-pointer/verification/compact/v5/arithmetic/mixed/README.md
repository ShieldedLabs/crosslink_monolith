# Unreduced and mixed products for verification

Use the scalar, host, wide, NEON, YMM and XMM output directories on
LEAN_PATH. Pass the host output directory containing the cross sysroot.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates /new/scratch/directory /absolute/host-products-output
```

RustMixed.mixed_ok and RustArm.mixed_ok prove the mixed product by one
base-field scalar on the x86-64 and Apple profiles. They include the
0x01 immediate selecting high and low x86 lanes and the Apple register
duplication. The paired mixed_correct theorems include reduction through
the actual F192Unreduced.reduce paths and agreement with multiplication
by the word embedded in FlatProtocol.Algebra.

RustMixed.wide_ok and RustArm.wide_ok establish the actual three
unreduced coefficients for an extension product. In each profile,
reduce_ok proves agreement with Deferred.finish on any such triple of
128-bit polynomials. The x86 proofs reuse the XMM extraction and the
Apple proofs reuse the NEON schoolbook identities.

Deferred.finish_merge proves linearity of reduction over XOR. Both
dot_correct theorems show that folding the unreduced products with
coordinate-wise XOR and reducing once equals the model dot product.
This last result concerns arithmetic on supplied lists. Aeneas currently
does not translate the flattened mutable zipper in BitXorAssign at
gf2_64x3.rs lines 500–504. That iterator, the input slices and the caller
are outside this check. The wrapper's xor probe is not an extraction root.

The trusted boundaries include the external intrinsics and array
semantics documented in the prerequisite packages, source translation,
native compiler, hardware and memory layout. RustArm.TypesExternal
only imports RustNeon.Bridge and defines no new declarations.
