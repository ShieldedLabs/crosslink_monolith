# Signature counts and WOTS chain correspondence

Run check.sh PATH_TO_PQ_FAT_POINTER NEW_OUTPUT with QuadStep.Addresses,
PathStep.Addresses and their dependencies on LEAN_PATH. The checker pins
the entire surrounding signature item. The extracted Rust projection covers
the complete pair of indexed chain loops from heads initialization to
the final array and the shared call method. The array clone dictionary
is implemented in Lean and unused in the two loops.

PlanCost.signature_eq decomposes the actual Algebra.signature definition
by definitional equality. PlanCost.signature_count gives exactly 561 new
calls for every starting plan and arbitrary identity, public key and hints.
The selected_count and exact_plans corollaries discharge the count part of
schedule matching. Ordered assignment and signer-index equality are still
needed.

ChainStep.chains_correct proves that the Rust command sequence, final
array of chain heads, row counter and Evaluation state agree with the
64-chain Lean loop. The hypotheses include the matching key, record of
the initial sink, capacity, alignment and digit array equality with the
Lean unranking function. This includes digits equal to zero, absent heads,
intermediate copies, step numbers and checked arithmetic.

ChainStep.upper_correct composes these loops with the extracted in-place
quad builder and the modeled path iteration using its extracted step.
ChainStep.layer_tail relates this composition to the exact layer in
Algebra.signature, conditional on the two fixed message words, decoded
counter inputs and digits. It gives a valid output row and 110 plus
height calls per layer. The surrounding Rust calls, digit extraction,
decoding and complete Builder.signature are outside this extraction.
