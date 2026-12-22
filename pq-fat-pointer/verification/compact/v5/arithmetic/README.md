# Native arithmetic correspondence

Run the projections and official kernel checks after a fresh
[v5 kernel check](../kernel.sh). Supply that check's output directory
and a new output directory.

```sh
bash check.sh /absolute/path/to/v5-kernel-output /new/arithmetic-output
```

| Rust implementation | Checked model |
| --- | --- |
| Portable verifier scalar | [Bit-vector arithmetic and field operations](scalar/README.md) |
| Portable primitives F192 | [Three-limb extension arithmetic](wide/README.md) |
| Host verifier scalar | [Intel PCLMUL and Apple PMULL](host/README.md) |
| Apple primitives F192 | [NEON scalar, two-way and four-way multiplication](neon/README.md) |
| Intel primitives F192 | [XMM scalar](xmm/README.md) and [YMM two-way and four-way multiplication](ymm/README.md) |
| Unreduced arithmetic | [Mixed products and reduction](mixed/README.md) |
| Algebra and equality weights | [Correspondence between the field model and the extracted arithmetic](bundle/README.md) |
| Terminal scaling | [Dispatch below the proved use bound](scaler/README.md) |
| Verifier squaring | [Extracted spread, reduction and Frobenius](square/README.md) |
| Active-row selector | [Native prefix weight](active/README.md) |

The proofs concern source arithmetic and the provided models of machine
intrinsics. Production control flow, slice invariants and transcript data
are proved separately.
