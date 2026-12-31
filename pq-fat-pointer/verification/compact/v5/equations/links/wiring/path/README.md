# Signature path traversal

Run `check.sh PATH_TO_PQ_FAT_POINTER NEW_SCRATCH_DIRECTORY` with Call.Correct
and its dependencies on LEAN_PATH. The checker pins the full path fragment
and compares the Charon/Aeneas translation of the loop body and shared call
method with the checked files. It verifies the transitive axiom closure,
local replay and fresh replay.

PathStep.path_correct compares the executed steps to the exact term
FlatProtocol.Algebra.path. Each step uses the projected native shift, bit
test, counter, key, flag and copy updates. The inclusive range itself is
a counted loop in Lean. The caller supplies a valid source row, capacity
for all remaining rows, matching key words, an initial index below two
to the shift, shift at most 14, height below 16 and a base with its lower
shift+4 bits zero. The natural number calculations for the FORS and
upper-tree base layouts are included in Addresses.

This theorem concerns path traversal. The surrounding Builder.signature
and Builder.quad loops remain distinct from this projection, as do the
conversion of signature bytes into the incoming words and the Rust
iterator implementation.
