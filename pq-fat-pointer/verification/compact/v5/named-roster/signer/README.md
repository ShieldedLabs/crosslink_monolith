# Release signer wiring

The flat prover and verifier share the signer wiring builder. Its lexical
scope now ends the borrowed name slice immediately after the initial hash
row is built. This lets pinned Aeneas translate the later FORS loop and the
full builder controller.

The release projection keeps the extracted signature controller, message
loop and path type. The checker regenerates the historical projection and
compares it with the audited one. It shares call, path, FORS, upper-tree
and external-operation definitions only after checking the generated bodies
and external declarations. The historical proof supplies the checked quad,
chain and WOTS adapters for the opaque operations.

- [Controller correspondence](NamedWorkerFlow.lean) covers the name
  and public-key branches, the first hash row and the traversal after it.
- [Schedule correspondence](NamedWorkerPlan.lean) proves that the worker
  emits all 561 calls and the exact sink operations of the independent
  little-endian plan. The theorem states the admitted path representation,
  selected name words and initial sink conditions explicitly.

This result covers a single signer worker. Connecting the release path
constructor and batched link evaluator to this worker, and proving the
final native pre-WHIR opening correspondence, remain separate obligations.

## Replay

Use a clean checkout of `c2d25e89b92d6e9e8049e7ff7737c23b824c9dc5` and
produce its official proof output with
`bash pq-fat-pointer/verification/compact/v5/kernel.sh --full NEW_HISTORICAL_OUTPUT`.
Load the pinned extraction tools documented in [the Rust verification
guide](../../../../rust/README.md), then run the release checker.

```sh
bash check.sh HISTORICAL_CHECKOUT HISTORICAL_FULL_STOCK_OUTPUT NEW_ABSOLUTE_DIRECTORY
```

The checker compares regenerated Lean models, audits the final declarations'
axioms and requests a fresh stock Lean replay of the dependency closure.

[The reference theorem](NamedWorkerReference.lean) starts from the
fixed-size Rust arrays and an empty assignment tape. It proves that
exactly row zero is replaced by the named message block. Later assignments
are preserved in order. The proof checks both the leaf and upper-tree
traversals and includes the prescribed final root comparisons.
