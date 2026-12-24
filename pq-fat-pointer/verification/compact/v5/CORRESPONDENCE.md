# Flat v5 verifier correspondence

For the current 88-byte named roster, the [standalone and caller-pinned
release theorems](named-roster/first-pass/NamedReduceVerifier.lean) prove
agreement of the extracted verifier with independent Lean byte verification
for every representable input. The [release audit](named-roster/README.md)
covers admission, the native transcript and Merkle queries, field arithmetic
and the reduction through the final WHIR opening.

The declarations below document the earlier 56-byte roster checkpoint
`c2d25e89`. The current audit reuses its checked arithmetic and WHIR
dependencies where the Rust source projections agree.

The independent Lean specification defines admission and the compact proof
checks. The composed theorem covers acceptance and rejection of every
representable statement and packet in the extracted controller with the
checked computational models. The caller-pinned entry checks the expected
vote, roster length, roster commitment and optional bitmap pin. The submitted
bitmap is always bound to the proof.

## Statements for review

| Boundary | Declarations | Evidence |
| --- | --- | --- |
| Public Rust entries | `NativeFlat.standalone`, `NativeFlat.accepts`, `NativeFlat.delivered` | [Entry theorems](equations/reduce/Reduce/Verifier.lean) |
| Admission, roster and trusted context | `NativeInstance.Matches`, `NativeReached.delivered` | [Native instance](NativeInstance.lean), [entry composition](NativeReached.lean) |
| Bytes, challenges and ordering | `ReaderNonce.grind_exact`, `ReaderTranscript.samples_window`, `NativeInitial.read` | [Transcript audit](NONCE.md) |
| Merkle leaf hashing, paths and query positions | `NativeLeafHash`, `NativeAuthenticated`, `WhirLocations` | [Leaf bridge](NativeLeafHash.lean), [authentication](NativeAuthenticated.lean), [query reads](WhirQueryReads.lean) |
| Flat prefix and arithmetic | `RustReduceStack.nativeAgrees`, `RustGkrControl.Machine.run`, `RustPackTape.run`, `RustPackPoints.run` | [Composition](equations/reduce/Reduce/Agreement.lean), [reduction](equations/reduce/Reduce/) |
| Signer wiring and scheduling | `RustSignature.checked`, `RustSignature.parallel_checked` | [Worker](equations/links/wiring/outer/RustSignature/Native.lean), [schedule](equations/links/wiring/outer/RustSignature/Parallel.lean), [Rayon contract](equations/links/wiring/parallel/README.md) |
| Ring switch, delayed claims and WHIR | `NativeExit.Layout.finish`, `NativeExit.suffix` | [Ring composition](equations/reduce/model/ReduceFinish.lean), [WHIR handoff](NativeSecond.lean) |
| Independent kernel replay | `FullAudit` | [Axiom audit](equations/reduce/FullAudit.lean), [reproduction](kernel.sh) |

## Historical gaps and execution assumptions

The GKR coefficient traversal still needs an end-to-end tie between the
deployed Rust loops and the checked transpose, memory and dot-product models.
The signer worker also has separate source proofs for weight preparation,
window reads and the final worker operations that still need to be wired into
the public theorem and replayed together at that historical checkpoint.
See the named-roster audit for the current discharge of the pre-WHIR
reduction premise and its execution contracts.

The environment supplies the prescribed BLAKE3 outputs and implements the
modeled behavior of the Rust standard library, allocation and host arithmetic
intrinsics. The parallel theorem covers every fault-free partition and join
schedule in the stated Rayon contract. Compiler correctness, hardware
semantics, resource availability and the chain origin of the pinned context
remain environmental assumptions.

The scope is standalone flat v5. Full two-child recursion, whole-chain
verification, cryptographic soundness and security budgets are separate work.
Release integration can use the caller-pinned entry after the node supplies
the trusted context.

## Reproduction

From this directory run `bash kernel.sh --full /absolute/new/audit-directory`
with the pinned tools under `verification/rust` installed. This assembles the
stock Lean project, regenerates the controller projections, audits declarations
and runs the official checker with `--fresh`. The optional `--leap`
development run uses a separate directory.

Use `bash check.sh /absolute/new/agreement-directory` for the byte-identical
decision corpus and the eight fixture storage comparisons.
