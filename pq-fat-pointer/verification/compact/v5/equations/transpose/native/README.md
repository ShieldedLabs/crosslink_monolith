# Flat verifier native operations

Run after the transpose, gate and forward checks with the arithmetic bundle
on LEAN_PATH.

    bash check.sh /path/to/pq-fat-pointer /path/to/adjoint-source /path/to/forward-output /new/output

* FlatTranspose.x86_weight and apple_weight instantiate PairFormula
  for the actual extracted two-lane multiply and scalar multiply
  operations. The first pair computes eq times rho raised to the gate
  index and eq times beta. The z coefficient multiplies x by beta squared.
* FlatTranspose.x86_block and apple_block apply the extracted unreduced
  multiply body to every coefficient and slice pair. They fold the six
  words by coordinate-wise XOR and execute the extracted reduction,
  giving the corresponding inner sum of checkValue. The accumulator is
  modeled by six words, using the checked Deferred.xorWords algebra.
  This does not extract the Rust mutable zip loop in BitXorAssign.
* FlatTranspose.actual_claim connects the initial word-layer claim in the
  Rust operand order to the exact FlatProtocol.Algebra bias and polynomial.

The controller projection separately runs the unchanged verify_scaled,
verify_outputs and opening bodies with a synthetic transcript,
symbolic scalar values and diagnostic layer stubs. It checks both layer
calls, the ordered expression for all 16,384 unreduced products and
the subsequent reductions, the order of samples and reads, and the
opening layout. It checks both equality branches independently.
The trace uses a 19-coordinate reduction point. It is an executable
differential check, outside the Lean kernel.

Intrinsic semantics, compiler correctness and transcript behavior
are outside the scope of this package.

With the checked-table candidate the controller also checks dispatch.
The success and final bad-word probes use checked tables for the 14, 4
and 8 coordinates respectively. The failed gate probe calls neither
table. These symbolic callbacks check argument order and dispatch,
leaving the actual checked table semantics to RustEqChecked.
