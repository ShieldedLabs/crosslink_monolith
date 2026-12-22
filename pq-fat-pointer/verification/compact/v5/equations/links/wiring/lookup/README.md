# Exact FlatProtocol signature evaluation

Run `check.sh NEW_SCRATCH_DIRECTORY` with the extracted Eval package,
FlatTranspose.Scalar and their dependencies on LEAN_PATH. The script builds
the eight modules, checks the transitive axiom closure, and invokes
leanchecker both locally and with --fresh.

RustEval.Lookup.parallel_correct relates an arbitrary number of projected
signature workers to FlatProtocol.Algebra.linkMap. Its schedule premise
requires that expanding each bounded list of native commands gives the
actual selected signature plan, including rule order, count and rank. Its
other premises are the protocol lengths for the represented field points.
The 18 columns are represented field values. The equality table capacity
for every worker is proved from the selector shape, signer count and rank.

The theorem supplies a successful Aeneas execution of each command list.
For those executions, the possible reduction outcomes are exactly the
linkMap result, including failure when a destination repeats. The reduction
model admits every permutation and binary partition. merge_reduced shows
an outcome always exists and reduce_unique proves that it is unique.

The proof factors the actual linkMap term by definitional equality. It
covers the Nat seen-array increment, rejection, rank offset, copies back
to output columns, literal contributions and exact Vector.set semantics.
The projection reconstructs the diagonal and row weights from the two
points and models the final dot products and reduction mathematically.
It does not verify Builder generates the supplied plans, iterator lowering,
hardware, or the Rayon runtime. The differential examples are separate.
