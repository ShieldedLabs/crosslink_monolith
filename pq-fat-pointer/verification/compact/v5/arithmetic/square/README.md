# Exact verifier squaring

After the scalar and bounded algebra checks, prepend their compiled output
(containing RustField.Unit) to LEAN_PATH. Run

    bash check.sh /path/to/verifier/src/field.rs /new/output

The single-entry wrapper invokes E::square. The extraction includes the
six spreading stages, both kinds of word casts, all three reductions and
the final constructor. No opaque Rust bodies occur in this extraction.

* RustSquare.spread_routed proves the six actual masks implement the
  claimed route for every input. Each step uses a kernel-decided finite
  table over the 128 possible indices, independent of the word contents.
* RustSquare.spread_product pairs and cancels the symmetric terms of
  carry-less multiplication and matches each spread word to the product
  of the input with itself.
* RustSquare.square_ok relates the fallible extracted code to
  ScalarBridge.times. RustSquare.square_correct maps all three output
  limbs to FlatProtocol.Algebra.mul on the input and itself.
* RustSquare.repeat_correct relates arbitrary repeated applications of
  that body to FlatProtocol.Algebra.frob. RustSquare.frob_add, frob_mul
  and frob_lt are algebraic corollaries on represented values.

The repeated-application driver is defined in Lean. Its caller's loop
bounds, byte decoding, and the surrounding ring-switch routine are separate
obligations. Trust in the pinned extraction, machine-word model, and
compiler is unchanged.
