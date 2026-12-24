# Flat verifier front end for the named-roster v5 format

The node’s [v5 roster format](../../../../engine/compact/src/lib.rs) puts
the 48-byte BLINCS key, 8-byte little-endian stake and 32-byte finalizer
name in each 88-byte row. Distinct roster seats must have distinct names.
They may have the same BLINCS key. A verifier still needs the trusted
chain context and must verify the compact proof body.

| Obligation | Lean declaration |
| --- | --- |
| The duplicate check compares exactly the 32 name bytes | [`NamedRoster.same_finalizer_iff`](NamedAdmission.lean) |
| Admission succeeds exactly for the specified positive stakes, distinct names, strict quorum and well-sized prefix. It returns the roster, hints and untouched proof suffix. | [`RustPilot.prefix_len_spec`, `RustPilot.admit_spec`](admission.patch), [`NamedRoster.admit`](NamedAdmission.lean) |
| The extracted 88-byte leaf and ordered 64-byte node match the independent BLAKE3 implementation | [`NamedRoster.Hash.leaf`, `NamedRoster.Hash.node`](NamedRosterHash.lean) |
| Every representable roster byte slice produces the specified padded tree digest, with the invalid-input result specified as zero | [`NamedRoster.Tree.standard_root`](NamedRosterTree.lean) |
| The portable driver checks framing, profile and trusted caller fields, then gives the backend the specified BLAKE3 seed over the statement, roster and hints | [`NamedRoster.Driver.seed_checked`, `verify_checked`, `verify_for_checked`](NamedDriver.lean) |
| The native decoder reads all seven fields and enumerates marked seats in bitmap order | [`NamedRoster.Decode.statement`, `marked_order`](NamedDecode.lean) |
| The native vector reader returns the specified ordered keys, names, digests and messages, or the specified parsing error | [`Compact.Portable.PathVector.read`](paths.patch), [`NamedRoster.PathInput.agrees`](NamedPathInput.lean) |
| Each decoded name belongs to its selected seat, and equality of full decoded names agrees with the admission duplicate check | [`NamedRoster.PathInput.names`, `same_name_iff`](NamedPathInput.lean) |
| Every admitted roster and hint slice feeds the reader successfully and returns paths in the specified order | [`NamedRoster.PathInput.from_admission`](NamedPathInput.lean) |
| The two-pass controller retains exactly the supplied proof suffix and compares both passes’ outputs, given correspondence of its callbacks | [`NamedRoster.Tape.agrees`](NamedTape.lean) |
| The caller-pinned portable entry agrees on every representable input when the concrete callbacks agree | [`NamedRoster.Tape.verify_for`](NamedTape.lean) |
| The native constructor re-encodes the submitted bytes, passes vote and bitmap guards, and creates the prescribed vote key, paths and seed | [Decoder and guards](NamedInstance.lean), [encoder](NamedEncode.lean), [constructor](NamedConstruct.lean) |
| Derived Rust equality compares each recorded scalar and every Merkle opening in order, including repeated queries | [Read equality](NamedReadEquality.lean) |
| The extracted message prefix consumes four finalizer words from the selected seat with the prescribed 32-byte block, BLAKE3 counter and flags | [Message row](NamedMessage.lean) |
| The extracted signer worker emits the independent named signature schedule, with all 561 calls and the exact sink updates | [Worker theorem](signer/NamedWorkerPlan.lean) |
| The release constructor selects the exact path and name used by each worker. Batch evaluation preserves signer order, coefficients and rejection of duplicate destinations. | [Constructor bridge](first-pass/NamedWorkerBridge.lean), [batch theorem](first-pass/NamedWorkerBatch.lean), [coefficient theorem](first-pass/NamedWorkerEvaluate.lean) |
| The link reader samples selector and column challenges in order and uses the checked named coefficient evaluator. The reference link decision retains the ring challenges in order. | [Challenge handoff](first-pass/NamedWorkerHandoff.lean), [link stage](first-pass/NamedWorkerLink.lean) |
| The extracted link entry passes the exact paths, key, equality table and challenge columns to the coefficient worker | [Link entry correspondence](first-pass/NamedLinksEntry.lean) |
| Native layout, compression, packing, named link evaluation and ring batching establish the exact target and callable opening basis for WHIR | [Reduction stages and entry](first-pass/NamedReduceVerifier.lean) |
| The standalone and caller-pinned extracted verifiers agree with the independent Lean byte verifier on every representable statement and packet | [Release verifier theorem](first-pass/NamedReduceVerifier.lean), [audit](first-pass/NamedReductionAudit.lean) |

Charon and Aeneas regenerate the portable driver, statement and path readers,
two-pass controller, constructor, and read comparison. The constructor model
binds the Rust library derive-key call to the independent BLAKE3 model on
its exact domain and vote bytes. The message projection preserves the
corresponding native signer worker source. Its sink laws describe the writes
that the arithmetic backend must implement.

The [native replay](first-pass/check.sh) checks the release call sites, walks
the proof from the admitted signer count and seed, and binds the second pass
to the original proof bytes and first-pass observation. The WHIR proof
verifies the openings and suffix checks from the supplied opening state and
enforces complete consumption. The [reduction theorem](first-pass/NamedReduceVerifier.lean)
discharges the pre-WHIR correspondence premise using the source-projected
Rust controller. It proves agreement on rejection and, on success, the
exact root, shape, transcript cursor, opening target and basis at every
point the WHIR verifier can query. The [independent reference](first-pass/NamedPrefix.lean)
computes the equations from the admitted named roster.

The link callback carries through the original signer ordinal. The
[parallel dispatch contract](first-pass/NamedWorkerDispatch.lean) covers
every modeled partition, join, permutation and cancellation. The
[extracted entry](first-pass/NamedLinksEntry.lean) connects that contract to
the exact captured paths, key and checked table. The audit relies on the
source checks and callback contracts for Rayon and native field operations.
The theorem concerns flat verifier behavior. Prover completeness,
cryptographic soundness and full recursive circuit enforcement have
separate proof obligations.

## Replay

Set up the [pinned Rust and Lean dependencies](../../../rust/README.md)
and run `bash pq-fat-pointer/engine/setup.sh` from the release checkout
to prepare its pinned leanVM sources. Run `bash check.sh NEW_ABSOLUTE_DIRECTORY`
from this directory for the front-end audit. Run
`bash first-pass/check.sh HISTORICAL_CHECKOUT NEW_ABSOLUTE_DIRECTORY`
for the composed native audit. It uses a clean checkout of historical commit
`c2d25e89b92d6e9e8049e7ff7737c23b824c9dc5` and that revision's pinned
formal workspace dependencies. Both scripts compare regenerated source models
and independently replay the built audit with stock `leanchecker --fresh`.
Development builds can pass `--leap` first and set `LEAP_TOOL`.

Pass `--signer` to `first-pass/check.sh` for the full joined signer audit.
It adds the historical worker and arithmetic dependencies, checks the
release wiring and link reader projections, and independently replays
`NamedWorkerFinalAudit` with the stock kernel.

Pass `--reduction` to regenerate the release link entry, layout, reduction
and both packing projections and replay `NamedReductionAudit`. The
layout check also compares all 1,024 signer counts in Rust. This audit
includes the historical arithmetic and WHIR proof dependencies, checks
the unchanged native source fragments it reuses and discharges the
reduction premise in both public verifier entry theorems.
