# Flat signature-link verification controller

With FlatProtocol and RustField.EqTable on LEAN_PATH run

    bash check.sh /path/to/pq-fat-pointer /new/output

When the dependencies are built for compact v5 and PathLink is also
on the import path, pass --compact-v5 as the third argument to check
the additional signer-recovery application.

* FlatLink.controller_correct identifies the verifier's two-stage
  control flow with FlatProtocol.Algebra.link as partial state readers.
  The equality includes all event lists, wrong token kinds, early
  termination, callback failure, both equality guards and the exact
  suffix consumed by a successful check.
* FlatLink.supported checks the required group capacity and block
  dimension for every supported signer count. FlatLink.dot_table
  proves agreement of equality-table dot products and the independent
  MLE definition. The projected event semantics even cover synthetic
  unbounded scalar tokens.
* FlatLink.recovered_exact specializes that result to PathLink's
  compact v5 restored signer and hint order. It requires a uniform
  compact v5 build. The version 4 and 5 roster widths differ.

The separate symbolic test uses the pinned Rust verify, verify_dot and
verify_points bodies. It compares expression trees for the guards,
reversal and sample order, all scalar truncation positions, callback
failure, claim widths and bit order over each of the 57 supported
distinct layouts. It uses instrumented transcript and field operations
and controls guard outcomes. Its 4,515 traces are outside the Lean kernel.

The optimized callback implementation is a separate obligation.
The controller theorem assumes neither success nor any particular
choice of evaluator, but both readers receive the same callback.

The checked-table projection includes the original packing import,
packed_dot loop, and the call to evaluate_with. The harness models each
table as a function of every input coordinate. It uses symbolic
callbacks for the signature and the equality-table implementations.
