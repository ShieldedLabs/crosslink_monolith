# Four-way signature tree builder

Run check.sh PATH_TO_PQ_FAT_POINTER NEW_OUTPUT with PathStep.Path and
its dependencies on LEAN_PATH. The command projects the complete indexed
Builder.quad method plus the shared call method, re-extracts the Lean
translation with Charon and Aeneas, compares both generated files,
and checks all local proofs and transitive axiom dependencies.

QuadStep.quad_correct covers all three nested loops over an in-place
mutable slice. For every valid input of 4^d entries with 1 ≤ d ≤ 3,
adequate address spacing, matching key and available rows, the projection
returns a valid root without panic. It preserves the key, increments the
counter by exactly the modeled cost, and emits a command sequence whose
execution produces the extracted Evaluation result and whose assignments
match FlatProtocol.Algebra.quad in the same order. This includes missing
children, the slice update, unread child preservation, all checked index
and counter arithmetic, and the final unwrap.

The concrete trees use 16 and 64 entries, requiring 5 and 21 rows.
Addresses gives alignment and non-overlap within the two base-counter
expressions at the level of decoded natural numbers.

The call sites, byte decoding and surrounding Builder.signature are
outside this theorem. No signature validity or cryptographic security
claim follows from this package alone.
