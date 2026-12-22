# Compact v5 candidate

**[Full 2-to-1 recursion](FULL.md)** is the active goal. The merge sizes below measure the partial WHIR baseline with public reductions.

The [Rust prover](../../../engine/src/flat/v5.rs) and [one-layer merge](../../../engine/src/flat/recursion/v5.rs) are opt-in. The current CLI and the earlier BLINCS evidence retain their formats. No proof-version or deployment approval is implied.

## Public inputs

The caller independently selects v5, suite 1, profile 1 and rate 1. It must obtain the vote and roster from trusted context. The 238-byte public statement is the namespace (32), TFC hash (32), positive BFT height (8), flagged precommit round (4), roster length (2), exact signer bitmap (128) and roster root (32). All integers use little endian. The block may additionally pin the bitmap.

The flat header contains `43 46 50 05 01 01 00 00` and an exact 4-byte payload length. The marker changes the transcript initialization. The payload contains each 48-byte key and 8-byte positive stake in order, then 80 hint bytes per selected signer, then the proof. Count every stake in the denominator. The sum is below 2^74 and the scaled products below 2^76. Rust uses u128. Accept strict quorum only. The complete flat file must fit 1 MiB.

The merge header is `CLB3MR05` followed by four bytes for suite, profile, rate and arity. Each of the 2–8 child records contains a little-endian 4-byte reduction length, the complete reduction including explicit roster, and 24 bytes per nonfinal projection. The child’s standalone 12-byte header is checked at generation. Its version and parameters are fixed by the merge profile. The merge transcript binds the ordered statements, their lengths, the records and the header. Every occurrence has its own full roster. No reference flag is decoded. The parent body consumes the remaining bytes.

Reserve 519,552 bytes for unshared child paths and 12 for the flat header. This leaves at most 529,012 bytes per reduction and at most five projections. The envelope limit is 5,281,676 bytes including a separate 1 MiB parent body. The [earlier path estimate](../../recursion/RecCapacity.lean) assumes the specified schedule. Connecting every native schedule and all honest outputs to these bounds remains an obligation. The v5 format changes none of the 17-bit grinding checks.

## Evidence and boundaries

| Layer | Checked result | Scope left open |
| --- | --- | --- |
| Specification | [Width and profile changes](width.patch) instantiate the independent Lean definitions at version 5 in a separate project. [Size obligations](WideChecks.lean) use exact naturals and the wider Clean comparator. | End-to-end perfect completeness, soundness, honest attribution, profile adoption and quantitative security. |
| Lean verifier | The independent byte reader refines the v5 mathematical acceptance relation. It shares the mathematical BLAKE3, transcript and algebra with that relation. The separate raw-witness verifier checks all 6,656 signature bytes per selected signer. | These checks alone cannot justify any cryptographic assumption. |
| Rust correspondence | The [whole portable driver](../../../engine/compact/src/lib.rs) is [translated](RustRoster.lean) from Rust. Admission, all three borrowed ranges, the exact v5 header and the [caller’s checks](CompactCaller.lean) are proved on arbitrary machine slices, including malformed inputs. [Declaration types](declarations.txt) expose the premises. | The full decision is unconditional with the executable Lean kernels. In native Rust, the roster hash, transcript reader and algebra still have to establish their [three laws](../CompactKernels.lean) at the new widths. No verifier FFI or production theorem is inferred from the mixed model. |
| Roster commitment | [RosterTree.lean](RosterTree.lean) proves exact 56-byte row slicing, duplicate and stake checks on admitted inputs, power-of-two width, zero leaf padding, ordered internal hashes and the final digest. [The two hash laws](declarations.txt#L409) state the remaining assumptions of this traversal. | The portable tree is instantiated with Lean hash functions in the executable agreement check. Native single-block hash correspondence is separate. |
| Full parent recipient | [FullParent.lean](FullParent.lean) proves the extracted frame and caller decisions, including both bitmap policies, for all representable inputs. | [Body verification](FULL.md#recipient-checks) is a named premise. Circuit and proof-system soundness remain open. |
| Tests | [Digest-pinned fixtures](cases/certificates.sha256) include two full 1,024-signer batches, a 3-of-1,024 case and repeated full children. The [direct Aeneas run](cases/mixed.tsv) has 42 decisions, including one complete one-signer proof. | This samples executions. No hardware, timing, recursive cryptographic security or deployment certification follows. |
| Trust | A pinned nightly rustc, Charon and Aeneas produce the model. Stock Lean checks it with propositional extensionality, classical choice and quotient soundness. | Review the compiler and translator semantics, platform and OS, readable caller-owned buffers, allocation and hardware. Verify acceleration separately. |

## Reproduction

From this directory run `bash check.sh /absolute/new-directory [old-fixtures]` on x86-64 Linux with the [pinned dependencies](../../rust/README.md) available locally. The optional directory contains the signed M3 fixture batches. The default regenerates them separately. The fixture tool multiplies each 32-bit stake by 4,294,967,297, preserving the quorum ratio and every signature. The eight-child case alternates the two full statements four times. Its complete file is 1,455,868 bytes, with 258,256 bytes of parent proof. The two-child file is 524,388 bytes, with 224,976 bytes of parent proof.

`bash kernel.sh --leap /absolute/new-directory` is for development. For official evidence use a different fresh directory with `bash kernel.sh /absolute/new-directory`. It checks the locked sources, regenerates the complete Charon/Aeneas extraction and compares all bytes, builds every local module without Leap, checks declaration dependencies and runs `leanchecker --fresh -v WideAudit`. Dependencies are shared at the pinned revisions. `modules.txt` and `model.sha256` in the resulting project identify the actual inputs. The source overlay preserves the previous [v4 checkpoint](../README.md).
