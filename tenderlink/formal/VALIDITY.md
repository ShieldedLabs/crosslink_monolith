# External validity, separately from agreement

`validity_unbounded.lean` adds a checked operational wrapper around the existing
unbounded tenderlink protocol. It does not alter `unbounded*.lean`, the generic kernel,
production code, or the finite/composition models. **External validity does not
follow from agreement.** The wrapper embeds in the original `Reachable` relation,
so its certificates also satisfy the existing agreement theorem, independently
of whether application judgments are sound.

## Exact domains and semantic premises

The main theorems quantify over arbitrary `Node` and `Value` types, arbitrary
natural-number rounds, and every finite reachable history. There is no fixed
roster cardinality, value enumeration, round bound, message-arrival requirement,
fairness, or validation-termination premise. Every finite position of a possibly
infinite checked behavior is covered by `behavior_reachable`.

* `valid : Value → Prop` is a **fixed objective predicate for one agreed parent
  and application context**. `Value` denotes exact semantic values, not freely
  reinterpretable body IDs. Parent/context authorization and collision-free,
  canonical ID/body binding remain external obligations.
* `judges : Node → Nat → Value → Prop` records a signer's successful validation
  judgment. It need not be complete or decidable, and different nodes need not
  give the same verdict or finish validation. Round-dependent judgments must
  still be sound for the same fixed objective predicate.
* `CheckedStep` keeps precisely the original PV, PC, jump and stutter guards,
  adding only `judges n (S.round n) v` to a correct signer's **nonnil PC** action.
  This judgment is an enabling premise of that action, not a derived property
  of a quorum. Nil PC requires no judgment. PV remains as permissive as before.
  `CheckedStep.kernelStep` erases this additional check to give an actual `Step`.
* Initial correct PC history is empty, and faulty signatures remain as permissive
  as the original authenticated ghost model. No soundness is asserted for faulty
  PCs. No extra signature-provenance assumption is inserted into the original
  transitions: `pc_provenance` derives correct-PC judgment provenance by induction.
* `Sound judges valid n` means only that this signer's successful judgments imply
  objective validity. This is a semantic assumption about the host, not a theorem
  about host code. Soundness of all signers is **not** required.

## The theorem chain and the weaker validity-only condition

| Theorem | Premises and conclusion |
|---|---|
| `CheckedReachable.kernelReachable` | Every checked history is an original authenticated kernel history. |
| `pc_provenance` | Checked reachability implies that every correct nonnil PC has its own signer's round/value judgment. |
| `sound_pc_valid` | A correct PC in a checked history is objectively valid when its signer's judgments are sound. |
| `certificate_valid_of_sound_witness` | For an arbitrary certificate acceptance predicate over signer sets, every accepted set needs **one** signer with PC judgment provenance and sound judgments. Then each accepted PC certificate is valid. No `Quorums`, honest pairwise intersection, voting rules, or weight bound occurs in this theorem. |
| `certificate_valid` | Specializes that lemma to checked histories: every quorum must contain a correct, judgment-sound participant. Other correct signers can have unsound judgments. |
| `weighted_certificate_valid` | Uses `Network.quorum_correct` to supply that witness if all correct judgments are sound. `Network` already carries `3 × faultyWeight ≤ totalWeight`, and its strict quorum is `2 × totalWeight < 3 × signedWeight`. These stronger agreement assumptions suffice here but are **not claimed necessary for validity alone**. |
| `checked_agreement` | Uses only the embedding and original `Tenderlink.agreement`; no objective validity or judgment-soundness premise. |

The generic witness theorem accepts an arbitrary PC record relation and derives
validity from separate judgment provenance and soundness. It does not assume the
conclusion (valid certificates) under another name. Its acceptance predicate can
select just the certificates admitted by an application; it need not accept all
mathematically possible signer sets. A witness may differ between certificates.
No optional weighted fault threshold is presented as globally necessary.

The `Quorums` interface used for the operational wrapper already contains honest
pairwise intersection for agreement. That bundled interface is **not** evidence
that pairwise intersection is logically required for external validity: the
independent `certificate_valid_of_sound_witness` theorem explicitly omits it.

## Nonvacuity and negative control

`Tests.arbitrary_round_valid_certificate` constructs a checked reachable
certificate for **every `r : Nat` and every value with `valid v`**. Its roster is
one correct unit-weight signer, and the history consists of an optional positive
round jump, a nonnil PV, and a polka-backed nonnil PC. Judgment is exactly `valid`
for this witness and therefore sound by identity. This is an existential
reachability witness, not a liveness theorem. The closed positive instance
`Tests.valid_certificate_at_every_round r` explicitly certifies Boolean `true`
under the objective predicate `v = true` at every round.

`Tests.agreement_without_validity r` constructs a checked reachable symbolic
Boolean certificate at every natural round with always-successful judgments and
objective validity `v = true`, but certifies `false`. It proves original
reachability, original agreement for all certificate pairs in that history,
objective invalidity of the certified value, and failure of judgment soundness.
This is an abstract negative control: no real body, key, node, network, database,
or application attack is constructed. It demonstrates that even checking a
`Valid` judgment is insufficient if that judgment is unsound.

## Rust boundary: what remains unproved

The actual nonnil-PC branch in `src/engine/core.rs:674–714` checks
`self.d().statuses[s.index] == Status::Valid` before establishing the polka/lock
and materializing the PC. This is the source-level analogue of the wrapper's
extra judgment premise. The existing extracted-branch Kani harness
`vote_guard_boundary::pc_emission_implies_current_polka_and_lock_all_u64` also
asserts `Status::Valid` on PC emission
(`machine_arithmetic_guards.rs:128–167`, assertion at `:156`;
`MACHINE_ARITHMETIC.md:116` and `BOUNDARY_REVIEW.md:61–85` give the scope). Its
previously retained `results/boundary-review-kani.log` reports SUCCESS for that
assertion and all 13 harnesses. Those source/log entries were inspected here,
not rerun. This uses a one-slot mock and semantic commit/sign/emission shims,
supplies row weight, and assumes its quorum implies an actual matching polka;
it is not end-to-end Rust refinement. Neither branch checking nor that harness proves
that the host judgment is semantically sound. The following remain **unproved
by this Lean artifact**:

1. Soundness of the host/application callback against the authorized parent and
   complete ledger rules; correctness of cached or reused validation results.
2. Canonical ID/body binding, cryptographic collision resistance, scope and
   namespace binding, and correct mapping of a returned verdict to that body.
3. End-to-end refinement of Rust execution, recovery, statuses and callback tags
   to this symbolic checked history.
4. Agreement on the parent/context and configuration, retired-key security,
   durable authority and composition/admission contracts. The separate
   `composition_unbounded.lean` theorem addresses abstract authorization and
   agreement, not application semantics.

In particular, the model does not manufacture soundness by declaring all values
valid, and does not put objective validity into the generic kernel guards.

## Rechecking and evidence

**Observed PASS, 2026-11-29 15:00 UTC:** fresh trust-zero compilation of both
original imports and the complete validity file, including all three positive/
negative witness theorems, completed successfully. The exact output and source
hashes are in `results/validity-final-check.log`; its final marker is
`VALIDITY_FRESH_TRUST_ZERO_PASS`. All 15 printed validity proof dependencies
are axiom-free or use only `propext`, `Classical.choice`, and `Quot.sound`.

The checked toolchain is Lean **4.19.0**, core/Std only. Each functional invocation
uses `-t0 -j2` (trust level zero and two workers), an OS virtual-address limit of
4 GiB, a 600-second timeout, and the shared lock
`/home/sam/.cache/serenum_release/memory-perf.lock` in shared mode. These are
functional checks, not timing/memory measurements. Fresh private imports are
compiled from pinned source, never borrowed author `.olean` files.

The reproducible command shape, from this worktree root, is below. `build` must
be a fresh private directory, and `source` denotes the directory holding the
pinned `unbounded.lean` and `unbounded_protocol.lean` inputs in the integrated
checkout. The binary is externally supplied; nothing is installed or configured.

```sh
lean=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean
source=tenderlink/formal
build=$(mktemp -d "$PWD/tenderlink/formal/results/validity-recheck.XXXXXX")
cp "$source/unbounded.lean" "$source/unbounded_protocol.lean" "$build/"
export LEAN_PATH="$build"
export lean build
flock -s -w 120 /home/sam/.cache/serenum_release/memory-perf.lock \
  timeout 600 sh -ec '
    ulimit -v 4194304
    "$lean" -t0 -j2 --root="$build" -o "$build/unbounded.olean" "$build/unbounded.lean"
    "$lean" -t0 -j2 --root="$build" -o "$build/unbounded_protocol.olean" "$build/unbounded_protocol.lean"
    "$lean" -t0 -j2 --root="$PWD/tenderlink/formal" -o "$build/validity_unbounded.olean" "$PWD/tenderlink/formal/validity_unbounded.lean"
  '
```

`#print axioms` is included for every exported proof and both witnesses. The
final log must contain no `sorryAx`, custom axiom or native oracle. The normal
Lean logical foundations `propext`, `Classical.choice`, and `Quot.sound` are the
only possible reported dependencies here; the generic witness lemma is
axiom-free. Trust remains in Lean, its core/Std libraries, the formalization and
the explicitly unproved correspondence/host premises above.

Scoped raw logs retain the failed `-M3072` tool-option attempt (this binary rejects
its translated `max_memory` configuration), the initial elaboration failure from
constructor-pattern arity, the focused corrected check, and the fresh final
check. Failed attempts are not counted as passes. Source/tool hashes are retained
in `results/validity-*.sha256`; existing composition logs/pins are unchanged.
