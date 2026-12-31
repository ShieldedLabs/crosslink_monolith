# Flat forward evaluator

After the gate loop check run

    bash check.sh /path/to/gate-output /new/output

The same LEAN_PATH is required. The endpoint theorems are
FlatTranspose.exact_bias and FlatTranspose.exact_check. They equate
FlatProtocol.Algebra.gateMap to the represented three-word field model
of the IV constant and the verifier's final 256-by-64 weighted slice dot
product. The length premises are a gate point of length 14 and, for
the final check, 64 slices.

* Primitive proves the exact 32 iterations of Algebra.adder and all
  positions of Algebra.mix.
* Eval rewrites the actual imperative Algebra.circuit loop into folds.
* Compiler and Scheduled process the concrete emitted tape in groups
  of five instructions, from the initial 16 state slots and 16 message
  slots. A kernel decision checks every operand, carry number, rotation,
  updated state slot and message permutation. The final slot map must
  match and the input tape must be exhausted.
* Simulation and Rounds show the correspondence of the two executions
  through the 112 half-rounds on arbitrary represented field inputs.
* Forward covers the eight final XOR words and proves the full ordered
  list equality. It discharges ForwardAgrees for both verifier calls.

The dependency on the generated tape is checked in Lean. The remaining
Rust-to-model correspondence uses the separate symbolic projection in
the transpose package. It does not prove Rust iterator or allocator
semantics. This proof establishes arithmetic identities only. It does
not assess transcript security or cryptographic assumptions.
