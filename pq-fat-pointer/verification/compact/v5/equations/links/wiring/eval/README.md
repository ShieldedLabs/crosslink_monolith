# Extracted signature wiring updates

Run `check.sh PATH_TO_PQ_FAT_POINTER NEW_SCRATCH_DIRECTORY` with pinned
Charon, Aeneas, stock Lean, RustMixed.Merge, FlatTranspose.Scatter and
WireGuard. The script projects the Wiring trait and Destinations and
Evaluation bodies unchanged, supplies arithmetic signatures and four
monomorphic entrypoints, and checks both generated Lean modules byte for byte.
It checks the axiom closure and replays the kernel locally and with --fresh.

RustEval.schedule_correct covers every sequence of valid fix, copy, key
and zero-suffix calls. It proves that each extracted array access, shift,
index addition, key comparison and branch succeeds, that a zero overlap
flag is equivalent to Wiring.Distinct, and that the folded accounts yield
the dense constant and all 18 projected weights. The machine sink has 561
rows. A fixed column is below 18. Copies fit the row and have at most four
lanes. Suffix starts range from 4 through 12. The diagonal input is assumed
to equal the rowwise product of random and equality weights.

The arithmetic external functions use the three-word and six-word models
of the separate field packages. Eval.Kernels connects both x86 and Apple
literal products and full unreduced products, including exact six-word
agreement before reduction. Addition is three limb XORs. The accumulator
merge models the mutable zip loop by Deferred.merge, whose flattened
elementwise specification is Deferred.merge_flatten.

The commands are an input to this theorem. It does not extract Builder,
Rayon, the diagonal setup or the final iterator-based reduction.
Eval.Ledger.accounts incorporates the final shared-key contributions
mathematically. The separate schedule differential compares the command
source and projected results against executable examples.
