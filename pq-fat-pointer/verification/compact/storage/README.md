# Retained BLAKE3 witness columns

The [Intel flat optimization](../../../native-blake3/src/sumcheck/projected.rs) keeps one transposed witness with 11,904 bit positions per call. Each plane holds 64 calls. Between the early and dense reductions, four rounds need just the XOR of corresponding operands in two halves. The carry bits are already supplied by the witness. With those bits fixed, the input wiring is linear in characteristic two and the common IV cancels in a difference. The quadratic product is taken **after** the two weighted operands have been formed.

The [model](Projected.lean) starts from correctly transposed columns. In a slot numbered `t` with width `w`, the scalar definition reads calls `2*w*t+i` and `2*w*t+i+w` for `0 ≤ i < w`. With 574,464 active calls there are 8,976 complete planes. The unused suffix of the surrounding power-of-two domain contributes zero.

| Round | Width | Planes per group | Slots per group | Source order | Live slots | Domain |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| 4 | 16 | 2 | 4 | Byte offsets 0, 4, 2, 6 | 17,952 | 32,768 |
| 5 | 32 | 2 | 2 | Low and high 32 bits | 8,976 | 16,384 |
| 6 | 64 | 2 | 1 | Plane 0 XOR plane 1 | 4,488 | 8,192 |
| 7 | 128 | 4 | 1 | Planes 0 XOR 2 and 1 XOR 3 | 2,244 | 4,096 |

## Technical review

Each question below concerns implementation evidence supporting HASH-02 and HASH-06. All declaration reviews remain pending.

| Question | Lean evidence |
| --- | --- |
| Does each key read the intended two halves, with full bounds and exact byte order? | [Guarded reads](declarations.txt#L85) and [keys](declarations.txt#L96) |
| Do the supplied carry bits and both IV terms contribute exactly as in the BLAKE3 gate model? | [Inputs](declarations.txt#L112), [cancellation](declarations.txt#L120) and [carry gates](declarations.txt#L296) |
| Does the method preserve the entire weighted quadratic coefficient, including the inactive suffix? | [Curvature](declarations.txt#L175), [shape](declarations.txt#L190) and [all groups](declarations.txt#L225) |
| Is every register bit accounted for, including the post-wiring byte layout? | [Coverage](declarations.txt#L260), [linear wiring](declarations.txt#L277) and [key order](declarations.txt#L298) |
| Do repeated three-word or four-word bucket updates expose the same three limbs? | [Readback](declarations.txt#L328) |

The proof of [late_eq](declarations.txt#L230) allows arbitrary field weights in characteristic two and requires complete groups. It does not prove the production transpose, lookup tables, SIMD instructions, memory discipline, field implementation, Fiat–Shamir schedule or cryptographic soundness. The guarded reader in the model checks malformed group inputs. The Rust implementation relies on its own entry conditions. [Executable checks](ProjectedChecks.lean), Rust comparisons and [measured outputs](../../../measurements/2026-12-22-full-pair/MEMORY.md) provide separate evidence.

## Replay

Run the following from this directory with distinct new absolute paths. The [script](check.sh) uses the v5 workspace generator to select the 64-bit stake version of the shared model. It checks the [source pins](inputs.sha256), rebuilds the local imports and compares the audit with [the checked list](declarations.txt).

```bash
bash check.sh /absolute/new-development leap
bash check.sh /absolute/new-official stock
```

The development audit using Leap 4.35-0.10 and the 22 December 2026 release audit using stock Lean 4.35.0 matched after removal of source-location prefixes. The official run started in an empty directory with no Leap artifacts. It replayed `ProjectedAudit` with `leanchecker --fresh`, then individually replayed the 14 local dependencies, the model and the executable checks. The dependency audit covered 197 declarations in `Projected`. It allows only `propext`, `Classical.choice` and `Quot.sound`.

* Model SHA-256 `170d88e0ee878cf2356f82eb4eb24cf2644130a9d02a5fcc00ce79f17a5316f6`.
* Widened `FatPointer.lean` SHA-256 `7552ad2fdde476dcd30806e27e6b82c1750a246bf51b18a594a14f9baf54cb8c`.
* Audit SHA-256 `b5a3d5e6fe96d71906f843366b5472f32098c0f12aacfbb599cc468ea9914856`.

The focused Rust checks passed both with native AVX2 and GFNI and with an x86-64 build without either. The latter forces the test kernels only. The shipping cache is selected by the full-size tier-zero guard on AVX2 and GFNI.
