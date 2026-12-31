# Portable F192 and the flat scalar model

[Bridge](RustWide/Bridge.lean) identifies the three F192 words with
the verifier field words in order. For all pairs, `RustWide.add_correct`
and `RustWide.mul_correct` prove total successful execution and equality
with scalar XOR and `FlatProtocol.Algebra.mul`, respectively. Multiplication
covers assembly of the three unreduced products, splitting into pairs of
words, rejoining them and reducing each coefficient.

[check.sh](check.sh) pins and copies the verifier field file and both
primitives field files unchanged into a temporary wrapper crate.
[lib.rs](lib.rs) reexports the verifier field and supplies the surrounding
crate's marker trait for Rust type checking. The two wrappers call the
portable F192 addition and multiplication implementations. No optional
features or hardware acceleration are selected.

With the RustField check complete, add its output directory to LEAN_PATH
and run this command with the same tools.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates /new/scratch/directory
```

The Aeneas external model uses RustField's bit-vector definition of
`u64::reverse_bits` and the [array map semantics](RustWide/FunsExternal.lean)
of threading a mutable closure left to right. The claim has the same
translation and machine-model assumptions as RustField. It covers
scalar operations in the software configuration. Intrinsics, SIMD,
transcript processing and binary compilation remain outside this check.
