# End-to-end signature link evaluation in the modeled flat controller

Run `check.sh NEW_SCRATCH_DIRECTORY` with Window.Correct and FlatLink.Controller
and their dependencies on LEAN_PATH. The checker builds the Lean files
and audits local and fresh stock kernel replays.

* LinkRun.callback instantiates the flat link callback with both host worker
  models, using the Aeneas result destructor and a fold of the returned
  constants and 18 weights. The theorem allows every natural number in the
  three input lists, including synthetic out-of-range values.
* LinkRun.controller proves equality of partial event readers for either
  host and all supported signer counts. All early exits and trailing events
  are included. It discharges the shared Evaluate assumption in
  FlatLink.controller_correct using the worker and sink proofs.
* LinkRun.equations replaces the link table in the complete modeled
  FlatProtocol.Algebra.equations reader. The gate table and all other
  phases are held fixed.

The remaining schedule premise states that the bounded command lists
expand to the selected plans from the exact statement, roster and hints.
It does not assume the assignments are distinct or that the evaluator
returns a correct value. This premise is separate from the Builder.call
and path iteration proofs and from the symbolic tests. Worker slicing,
equality-table generation, control flow of the outer verifier, and the
parallel runtime have the abstraction boundaries described by the
respective packages. This is a functional correspondence result.
