# Portable scalar arithmetic for the flat verifier

The two single-operation wrappers in [lib.rs](lib.rs) call the pinned
`verifier/src/field.rs` implementations of `E + E` and `E * E`. The
extraction uses the portable branch on x86_64 Linux with no Cargo features
and overflow checks enabled. [check.sh](check.sh) checks the source hash,
extracts the wrappers with Charon and Aeneas, and compares the results
byte for byte with [Types](RustField/Types.lean) and
[Funs](RustField/Funs.lean). [FunsExternal](RustField/FunsExternal.lean)
supplies the semantics of Rust's `u64::reverse_bits` using Lean's
`BitVec.reverse`.

Run with the roster pilot's pinned Rust, Charon, Aeneas and Lean tools
on PATH. Set LEAN_PATH to include their Lean dependencies and the
compiled FlatProtocol module, as for a joint replay.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates/verifier/src/field.rs /new/scratch/directory
```

## Results

* [ScalarBridge](RustField/ScalarBridge.lean) identifies the three machine
  words with a natural number below 2¹⁹² and proves round trips in both
  directions on this domain. The extracted addition returns the XOR of
  the encoded values.
* [Masked](RustField/Masked.lean) controls carries in the packed integer
  multiplications. Below any output bit of its lane, a sparse term
  contributes at most one fifteenth of the lower mask. For the 64-bit
  output there are at most fifteen contributing terms. [Class](RustField/Class.lean),
  [Low](RustField/Low.lean) and [Carryless](RustField/Carryless.lean)
  apply that bound to the four bit classes and put the reversed high
  half back in place. The resulting 128-bit word is the XOR convolution
  of all 64 input bits.
* [Base](RustField/Base.lean) proves totality and linearity of reduction.
  [Reduce](RustField/Reduce.lean) shows how reduction interacts with a
  single shift. [BaseCorrect](RustField/BaseCorrect.lean) connects that
  result to each iteration of `FlatProtocol.Algebra.kmul` and proves
  `ScalarBridge.base_correct`.
* [Kmul](RustField/Kmul.lean) proves distributivity in both operands of
  the independent model. [Extension](RustField/Extension.lean) uses these
  identities for all six base products. `ScalarBridge.extension_correct`
  proves successful execution and equality with
  `FlatProtocol.Algebra.mul` for all pairs of Rust extension elements.
  It has no remaining base arithmetic premise.
* [Equations](RustField/Equations.lean) checks finite sequences of
  arithmetic operations including dot products, point equality weights,
  Horner evaluation and layer claims against the corresponding
  FlatProtocol definitions. Theorems on lists concern the arithmetic
  on supplied values. Slice lengths, iterator execution, parsing,
  transcript order and control flow have their own obligations.
* [Audit](RustField/Audit.lean) checks every local proof module for
  axiom dependencies beyond the standard three and prints dependencies
  for the public results. The replay script also runs the Lean kernel
  checker over local declarations and a fresh replay with their imports.

The claims rely on source translation through rustc, Charon and Aeneas,
the Aeneas machine model and the external bit-reversal definition.
The host-accelerated carry-less multiply, the distinct F192 path,
scaled lookup tables, the native binary and cryptographic security
are outside this result.
