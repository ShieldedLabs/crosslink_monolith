# Signature schedule and streaming-evaluation differential checks

Run with FlatProtocol on LEAN_PATH and the Rust toolchain and engine
Rayon dependencies available locally.

    bash check.sh /path/to/pq-fat-pointer /new/output

The test projects the Rust builder and its WOTS decoder, destinations,
streaming evaluator, weight tiling and Rayon reduction directly from
the pinned source. The schedule is executed on sixteen deterministic
identity, public-key and hint combinations. This includes the shared-key
and exceptional-key paths, zeros, all ones, alternating digest bits,
and variable WOTS chains. The ordered assignments printed by Lean's
FlatProtocol.Algebra.signature and the Rust builder must be identical.
The Lean plan stores rules in reverse emission order, so the comparison
reverses that list once.

The second check runs both the streaming evaluator and an independent
recording sink. Instead of choosing random field elements it gives
each selector, evaluation coordinate and column its own formal
variable. The instrumented arithmetic expands both results into sorted
lists of monomials, retaining the literal u64 and every multiplicity.
The streaming reductions and the direct fixed/copy rule contributions
must match for the constant and each of the eighteen output columns.
Sixteen individual paths and four mixed batches are checked. The probe
also tests all 1,024 possible starting ranks in a twenty-bit selector
window, including both sides of every low-table boundary.

This is a finite executable differential check. It does not prove the
general schedule, Rust-to-Lean equivalence, SIMD instruction semantics,
or termination of arbitrary parallel programs. The arithmetic here
models reduction by its linearity, proved separately for the verifier.

Each of the 20 symbolic batches is checked twice. One run uses evaluate
with its original serial wrapper, the other evaluate_with with an
instrumented checked-table stub that verifies the split and call order.
These checks cover dispatch and table indices, assuming both primitives
return the modeled table.
