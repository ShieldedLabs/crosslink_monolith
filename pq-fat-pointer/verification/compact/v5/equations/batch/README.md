# Flat opening claim batching

The exact native `batch_slice` and `claim_eq` loops are projected from
`engine/src/flat/mod.rs`. The two Charon/Aeneas outputs are regenerated
and compared byte for byte. The external field operations are the
previously checked portable extension-field operations.

`RustBatch.batch_exact` relates the reverse traversal to the independent
polynomial, with the ring target at exponent zero. The result applies
to both the batched target and basis evaluations, given the corresponding
claim callback. `RustBatch.claim_eq_exact` proves the full product for
points of equal length. The caller must supply that length equality.

Run `check.sh` with the pq-fat-pointer directory and a new output
directory, using the pinned extraction tools. The stock RustField and
FlatProtocol proof outputs must be on `LEAN_PATH`.
