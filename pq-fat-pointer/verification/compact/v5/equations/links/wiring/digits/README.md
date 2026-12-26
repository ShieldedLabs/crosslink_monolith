# Native WOTS message decoding and the link callback

Run `bash check.sh PQ_ROOT NEW_OUTPUT` after building NativeWire.Checked.
Use the candidate indexed decoder in engine/src/signature_trace/wots.rs and the matching
flat builder in engine/src/flat/wiring.rs. The projection retains the
decoder, its constant binomial table and the builder's two-word message
expression. Charon and Aeneas regenerate Types and Funs before compilation.

* WordDigits.table_correct verifies the full table computation, including
  checked additions and reads. scan proves the indexed reverse slot pass.
* WordDigits.native_unrank verifies the Rust decoder on every u128 input.
  It handles all four masked ranks and proves equality of the entire
  64-byte output with the specification.
* WordDigits.message_pair identifies each of the three messages in an
  admitted native path. WordDigits.checked starts with those original
  paths and the native identity key. It returns the same acceptance,
  bias and 18 weights as the independent PathLink table on both host models.
  WordDigits.evaluate_eq relates this worker to NativeWire.evaluate.

The API compares the error case through NativeWire.decode. The panic text
and the rejected proof's error payload are outside that comparison. The
candidate indexed decoder is the formal target. The former iterator
version was compared separately by differential testing. The remaining
NativePlan and NativeWire boundaries still apply except for WOTS decoding.
This includes the outer Rust scheduling, parallel execution, compiler
correctness, CPU semantics and cryptographic assumptions.
