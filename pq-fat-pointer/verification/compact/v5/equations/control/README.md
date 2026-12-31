# Flat v5 GKR controller

[The Rust projection](project.py) retains the standalone `verify_scaled`
entry in `engine/src/gkr.rs`, the two guards in `verify_outputs`, their
read order and error propagation. The public entry fixes `xof = false`.
The projection preserves both XOF guards and replaces unreachable bodies
with explicit failures. The Lean theorem discharges both guards.

[The controller theorem](GkrControl/Controller.lean) runs the two
translated [layer readers](../layer/GkrTape/Physical.lean) on the physical
transcript. It verifies the 14 gate rounds, the three operands, the four
memory challenges, the two limbs, beta, the eight word rounds and every
one of the 64 ordered slices. A failed gate test returns `Blake3` before
the first memory challenge. This case needs no linear arithmetic premise.
A failed final test returns the same error after the last slice.

[The composition theorem](GkrControl/Run.lean) takes an accepted
compression sumcheck with its first-pass schedule. Given the active
weight and the [linear arithmetic contract](GkrControl/Linear.lean),
`RustGkrControl.run` proves agreement with the independent compression
equations for every continuation. Success retains the native transcript
at the start of the exact packing suffix. The capacity lemma covers
every supported signer count from 1 to 1,024.

## Source boundaries

* The pinned verifier selects `wiring_with(..., eq_table_checked)` and
  `eq_table_checked(&point)`. The projector checks both call sites and
  specializes the first to a fixed-function wiring callback. The final
  weighted dot-product loop is a second callback. The contract requires
  the exact bias and the evaluation of the very same table on the supplied
  points and slices. The concrete wiring, table and dot-product proofs
  must establish this contract separately.
* Charon and Aeneas use [typed external operations](ops.rs). The
  [adapters](GkrControl/FunsExternal.lean) bind reads to RustNonce,
  folds to RustGkrTape and field operations to RustWide. The two
  iterator collects are lowered to ordered vector maps.
  [The map proof](GkrControl/Arithmetic.lean) establishes their agreement
  with elementwise calls to the projected `from_scalar`, including
  repetitions. The adjustment to generated Lean adds a single
  `variable [Callbacks]` declaration, checked by exact comparison.
* The claim getter, scalar conversion on output and final opening
  construction have hand-written adapters. [The result proof](GkrControl/Opening.lean)
  includes every output field. As implemented in `gkr.rs`, the word
  point precedes the reduction point in `point`. The reduction point
  precedes the four memory coordinates in `memory_point` because of
  `splice(0..0, ...)`. The latter order differs from the record comment.
  Flat v5 passes only `point` and `slices` onward.
* The trace premise comes from the structurally successful first pass.
  This theorem covers the flat branch only. Compiler behavior, allocation
  success and the fidelity of the source projections remain assumptions.

## Replay

With the pinned tools and stock outputs for GkrTape, IntroRoute and
their dependencies on `LEAN_PATH`, run the following from this directory.

```sh
bash check.sh /absolute/path/to/pq-fat-pointer /new/control-output
```

The script checks the source pins, repeats extraction, compares the
generated modules, audits all local declarations, runs the stock checker
and requests a fresh replay of the complete import closure.
