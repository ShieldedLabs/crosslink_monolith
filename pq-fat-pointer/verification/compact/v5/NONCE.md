# Native v5 transcript review

Start with the [release verifier correspondence](named-roster/README.md).
This page locates the source and the model for the native transcript callbacks.

| Boundary | Source and statements |
| --- | --- |
| Scalar and digest reads, partial consumption, cached draws | [Rust transcript](../../../engine/upstream/crates/verifier/src/transcript.rs), [ReaderTranscript](ReaderTranscript.lean), [ReaderNonce](ReaderNonceGrind.lean) |
| Merkle traversal and ordered query occurrences | [NativeClimb](NativeClimb.lean), [NativeAuthenticated](NativeAuthenticated.lean) |
| First-pass replay and the original proof suffix | [NativeFirst](NativeFirst.lean), [NativeSchedule](NativeSchedule.lean) |
| Second pass and exact consumption | [NativeSecond](NativeSecond.lean), [WhirDomain](WhirDomain.lean), [release composition](named-roster/first-pass/NamedReduceVerifier.lean) |

Review the valid-buffer and capacity premises at the call sites, the first
error and remaining window on truncation, and the ordered observations shared
by both passes. The release audit lists the modeled host and execution
assumptions. Parent constraint enforcement is covered by the
[full-parent review](../../recursion/full/REVIEW.md).

## Reproduce

From `pq-fat-pointer`, with the pinned Linux tools in
[the extraction guide](../../rust/README.md), run:

```bash
bash verification/compact/v5/kernel.sh /absolute/new-output
```

Use [check.sh](check.sh) for tests against independent Lean decisions and
[native observation records](FULL.md#native-observation-records).
