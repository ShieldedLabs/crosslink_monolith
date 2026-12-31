# Signature worker arithmetic

Run `check.sh NEW_SCRATCH_DIRECTORY` with Lookup.Parallel,
FlatTranspose.NativeBase and RustActive.Prefix, plus their dependencies,
on LEAN_PATH. The checker compiles, audits the axiom closure and runs
both local and fresh kernel replay.

RustEval.Window.host_agreement instantiates the indexed sink and the
Lookup theorem with both x86 and Apple arithmetic for each signature.
The theorem assumes the expanded command lists equal the selected
signature plans, and the two represented challenge lists have the length
specified by the protocol. It yields a common list of sink states for both
workers and the unique matching linkMap answer for every modeled reduction
order. A repeated destination gives the same failure on either host.

* Lanes uses the extracted four-lane host multiply for complete groups and
  the corresponding extracted scalar multiply for the tail.
* Tile proves that each partial 1024-entry tile and every successive
  low/high split computes the exact contiguous interval in the equality
  table. The proof covers arbitrary starting rows and length, subject to
  table capacity. Worker applies this twice for the 561-row rank and applies
  the same four-lane chunking to its diagonal.
* Patch folds the four repeated-key corrections into the own and fixed
  columns before reduction. Eval.Kernels gives literal multiplication
  agreement. Finish instantiates the extracted reducers and scalar products
  for every term of the 18-column dot products and handles the final
  contribution at columns 14 through 17.

Weights.at and evaluate_signature are modeled at the level of slices,
lists and scalar equations. The work does not extract iterator lowering,
Rust memory allocation, CPU intrinsics semantics, or Rayon scheduling.
It also does not discharge the separate schedule-generation hypothesis.
