# Compression verifier wiring

The [adjoint](adjoint/README.md), [gate](gate/README.md),
[forward](forward/README.md) and [native arithmetic](native/README.md)
packages compose the seven-round BLAKE3 wiring and the scaled GKR
equations. The verifier selects the checked equality tables on all
three query points. The source projection also checks the original
serial table selection for the prover.

Run `bash check.sh /path/to/pq-fat-pointer /absolute/new-output` with
the stock v5 and arithmetic proof outputs available on `LEAN_PATH`.
The source projections and symbolic expression comparisons complement
the universal Lean arithmetic proofs. They are a source review boundary
for iterator, allocation and intrinsic dispatch semantics.
