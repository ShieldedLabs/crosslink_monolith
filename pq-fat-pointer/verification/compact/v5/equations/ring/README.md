# Native ring switch

The [projection](project.py) retains the ring-switch coefficient, target
and basis loops and the closure returned by the Rust wrapper. The checker
regenerates those bodies with Charon and Aeneas. The loops traverse the
same slices and evaluate the same field formulas as the prior iterator
implementation.

[The proofs](Ring/Query.lean) connect the returned target and a call to the
actual basis closure to their independent mathematical formulas for 16
challenges and matching point dimensions. [The expansion](Ring/MapLaw.lean)
connects the eight target polynomial evaluations to one polynomial whose
coefficients apply the expanded Frobenius map to each slice. [The generator
identity](Ring/Generator.lean) is checked by the Lean kernel.

The arithmetic uses [the extracted verifier square](../../arithmetic/square/README.md)
and portable addition and multiplication. Host versions of multiplication
have separate [correspondence proofs](../../arithmetic/README.md). The
calling verifier needs to supply the exact challenges and keep the target
and basis bound to its proof statement.

Run with the audited RustSquare and arithmetic bundle directories, and the
FlatProtocol build on LEAN_PATH.

```sh
bash check.sh /absolute/path/to/pq-fat-pointer /new/ring-output
```
