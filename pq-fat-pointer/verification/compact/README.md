# Compact verifier correspondence

The 64-bit Zebra successor uses 56-byte roster entries. This directory records the earlier **v4** checkpoint with 52-byte entries. Its statement is 238 bytes. A flat proof is at most 1 MiB, including the 12-byte header. Do not transfer these results to another encoding or to the deployed v3 engine.

## What is checked

| Question | Result on v4 | Boundary |
| --- | --- | --- |
| Does the byte verifier implement the contract? | [`reference_refines`](CompactReference.lean) covers every configuration and pair of byte lists. The driver parses the frame, admits the exact roster, authenticates the commitment, reads the transcript and exhausts the equations. | It has its own framing and control flow, independent of Rust. It uses the M3 cryptographic evaluators directly. This is a reference interpreter, with no second independent implementation of those primitives claimed. |
| Which Rust instructions are covered? | The [source](driver.rs) is compiled together with the unchanged [admission crate](../rust/src/lib.rs). [`driver`](CompactDriver.lean) proves total correctness on arbitrary machine slices, including malformed ones, with [three backend obligations](CompactKernels.lean). [`word`, `supported` and `payload`](CompactPortable.lean) cover bounded reads, marker, suite, profile and exact size. [`compare_root`](CompactRoot.lean) checks the last 32 statement bytes. | Charon and Aeneas translate the driver, including the call to the same admission code. Their output is compared byte for byte. The generic backend interface is visible in [the translation](RustCompact.lean). |
| Can the whole decision run without postulating a backend? | [`mixed_refines`](CompactAgreement.lean) instantiates the model with executable Lean digest, transcript and equation functions. A normal rejection, a machine fault and divergence have different outcomes. [`mixed_agreement`](CompactAgreement.lean) requires no assumptions about the submitted inputs. | This is a mixed model. **Full native Rust correspondence remains open** until a Rust implementation establishes all three laws. The [native experiment](cases/native.rs) supplies tests only. |
| Does early rejection skip the input? | [`lengths_reject`](CompactDriver.lean) reduces before any byte operation. [`Gate.instrumentation` and `Gate.goals`](CompactLengths.lean) justify a gate model with two 8-byte lengths, two loads and at most three comparisons. No continuation costs enter a bad-length rejection. | The model starts with slices already in hand. It excludes file reads, list conversion and allocator overhead. Physical machine stack, compilation and hardware work bounds are open. |
| What about truth or signer attribution? | Acceptance agrees with the mathematical decision. The caller must supply the expected vote and chain context and bind any externally committed signer set. | These results give no cryptographic soundness, aggregate unforgeability, perfect completeness, recursion or production qualification. |

## Reproduce

Use the pinned [Charon and Aeneas tools](../rust/README.md), Lean 4.35.0 with the locked dependencies in both Lean workspaces and the local engine dependencies. Run on x86-64 Linux. The `check.sh` output directory must be new. The optional second argument points to a directory with the eight public v4 statement and proof pairs. Without it, a separate workspace regenerates them from the historical engine. Only the 16 digest-checked public files reach the compact cases.

```bash
bash kernel.sh --leap /tmp/compact-v4-dev
bash check.sh /tmp/compact-v4-final
```

The [translation script](translate.py) verifies the complete generated roster prefix before replacing it with its already-proved import. The rest of the Aeneas output is verbatim. [Project assembly](project.py) enforces identical dependency revisions across the two builds. The [official check](kernel.sh) starts with no project artifacts, uses stock Lean without a Leap search path, checks transitive axioms and replays `CompactAudit` with `leanchecker --fresh`. The [declaration listing](declarations.txt) identifies the goals and hypotheses. The [replay record](replay.txt) lists the measured checks. Compilers, the translation, the Lean runtime, the OS and hardware remain trusted as described in [the trust boundary](../rust/README.md#scope-and-trust-assumptions).

The [native test](cases/native.sh) uses engine revision `3625da72f271d083aa57d02a6817d32bf0512ee9` with the public event recording patch. The test reader schedules a separate transcript walk. The algebra stage replays the engine on the same input and requires identical events. Both paths use the same underlying transcript operations. The [comparison](cases/compare.py) independently pins the event streams to the earlier Lean public views. It checks 48 decisions against the native v4 oracle and four unsupported configurations for each fixture. [Direct model cases](cases/DriverCases.lean) also run a genuine one-signer proof through the translation. Their interpreter cost is unrelated to production verification time.
