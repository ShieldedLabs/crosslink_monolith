module

public import FlatExecution

/-!
# If the selected positions may depend on the submitted certificate

The basic authorisation contract fixes the whole public statement, including
the exact signer bitmap. A caller may instead know the vote, length and root
and receive the bitmap from the submitter. Each invocation still checks the
whole statement. This file isolates the *additional* obligation in that case.

All possible bitmaps share one authority record and one extractor. The
premises bound the event for the submitted bitmap in the joint experiment.
A bound for each separately fixed bitmap is insufficient as a premise here.
This extension changes no certificate parsing or consensus policy.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

namespace SigningRecord
variable (r : SigningRecord)

/-- Only the bitmap can vary. The vote, ordered roster, root, signing
    history and compromised set are fixed before the submission. -/
def withBitmap (mask : Octets 128) : SigningRecord where
  expected := { r.expected with bitmap := mask }
  members := r.members
  root := r.root
  uses := r.uses
  compromised := r.compromised

@[simp] theorem original : r.withBitmap r.expected.bitmap = r := rfl

theorem same_history (mask : Octets 128) :
    ((r.withBitmap mask).WithinBudget ↔ r.WithinBudget) ∧
    ((r.withBitmap mask).BoundedCompromise ↔ r.BoundedCompromise) :=
  ⟨Iff.rfl, Iff.rfl⟩

/-- Checking the fixed fields determines exactly which public bitmap,
    if any, can match the bytes. No choice of mask can change the vote,
    count or root carried by the authoritative record. -/
theorem matching_iff (st : Bytes) :
    (∃! mask, st = (r.withBitmap mask).expected.encode) ↔
      ∃ s, decodeStatement st = some s ∧ s.vote = r.expected.vote ∧
        s.seats = r.expected.seats ∧ s.rosterRoot = r.expected.rosterRoot := by
  constructor
  · rintro ⟨mask, same, _⟩
    exact ⟨(r.withBitmap mask).expected, (decode_iff ..).mpr same, rfl, rfl, rfl⟩
  · rintro ⟨s, decoded, vote, seats, root⟩
    have eq : s = (r.withBitmap s.bitmap).expected := by
      cases s
      simp_all only [withBitmap]
    have bytes := (decode_iff ..).mp decoded
    refine ⟨s.bitmap, bytes.trans (congrArg Statement.encode eq), ?_⟩
    intro mask same
    exact congrArg Statement.bitmap (Statement.encode_injective (same.symm.trans bytes))

/-- The actual bad event is existential over bitmaps. For fixed input
    bytes there is at most one matching choice. -/
def BadDelivery (S : System) (c : Config) (x : Submission) : Prop :=
  ∃ mask, (r.withBitmap mask).authority.Delivered S c x ∧ ¬ (r.withBitmap mask).Endorsed

/-- A candidate implementation's observation of the same event. -/
def BadExecution (run : Verifier) (c : Config) (x : Submission) : Prop :=
  Execution.Accepted run c x.request ∧
    ∃ mask, x.request.statement = (r.withBitmap mask).expected.encode ∧
      ¬ (r.withBitmap mask).Endorsed

theorem bad_iff {S : System} {run : Verifier} (format : Format S)
    (implementation : Refines S slice64 run) (c : Config) (x : Submission) :
    r.BadExecution run c x ↔ r.BadDelivery S c x := by
  rw [BadExecution, Execution.accepted_iff format implementation]
  constructor
  · rintro ⟨verified, mask, same, bad⟩
    exact ⟨mask, ⟨same, verified⟩, bad⟩
  · rintro ⟨mask, ⟨same, verified⟩, bad⟩
    exact ⟨verified, mask, same, bad⟩

end SigningRecord

variable {m : Model} {S : System} {c : Config}

/-- A proposed stronger authorisation premise. The same extractor must
    simultaneously bound both exceptions *over the submitted choice*.
    Neither the roster nor the history may be selected after seeing output. -/
structure BitmapAuthorisation (claim : Claim m S c)
    (record : claim.experiment.Auxiliary → SigningRecord) (roster sig : ℝ≥0∞) : Prop where
  live : Live claim.experiment claim.budget
  nontrivial : claim.extraction + (roster + sig) + claim.distribution < 1
  extract : ∀ a, (∃ z, InScope claim.experiment claim.budget a z) →
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      Close (claim.experiment.run a z)
        ((claim.experiment.joint a e z).map Joint.publicOutput) claim.distribution ∧
      (claim.experiment.joint a e z).toOuterMeasure
        {x | ExtractionFailure claim.experiment .strict z x} ≤ claim.extraction ∧
      (claim.experiment.joint a e z).toOuterMeasure
        {x | ∃ mask, ((record z).withBitmap mask).authority.RosterException S c x} ≤ roster ∧
      (claim.experiment.joint a e z).toOuterMeasure
        {x | ∃ mask, ((record z).withBitmap mask).authority.SignatureException S c x} ≤ sig

namespace BitmapAuthorisation

variable {claim : Claim m S c} {record : claim.experiment.Auxiliary → SigningRecord}
  {roster sig : ℝ≥0∞} (h : BitmapAuthorisation claim record roster sig)
include h

/-- Any choice made before submission is covered by the stronger goal. -/
theorem fixed (preset : claim.experiment.Auxiliary → Octets 128) :
    AuthorisationGoal claim (fun z => ((record z).withBitmap (preset z)).authority) roster sig := by
  refine ⟨h.live, h.nontrivial, ?_⟩
  intro a active
  obtain ⟨e, works⟩ := h.extract a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, knowledge, roots, signatures⟩ := works z scope
  refine ⟨cost, close, knowledge, ?_, ?_⟩
  · apply le_trans _ roots
    exact (claim.experiment.joint a e z).toOuterMeasure.mono fun _ bad => ⟨preset z, bad⟩
  · apply le_trans _ signatures
    exact (claim.experiment.joint a e z).toOuterMeasure.mono fun _ bad => ⟨preset z, bad⟩

theorem original :
    AuthorisationGoal claim (fun z => (record z).authority) roster sig :=
  h.fixed (fun z => (record z).expected.bitmap)

/-- One probability event over all possible submitted masks. There is no
    assumption that the submission or the mask is independent of the proof. -/
theorem endorsements (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z)
    (budget : (record z).WithinBudget) (cap : (record z).BoundedCompromise) :
    (claim.experiment.run a z).toOuterMeasure {x | (record z).BadDelivery S c x} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  obtain ⟨e, works⟩ := h.extract a ⟨z, scope⟩
  obtain ⟨_, close, knowledge, roots, signatures⟩ := works z scope
  apply (close {x | (record z).BadDelivery S c x}).1.trans
  rw [PMF.toOuterMeasure_map_apply]
  apply add_le_add_left
  let miss := {x | ExtractionFailure claim.experiment .strict z x}
  let hashes := {x | ∃ mask, ((record z).withBitmap mask).authority.RosterException S c x}
  let outside := {x | ∃ mask, ((record z).withBitmap mask).authority.SignatureException S c x}
  let law := (claim.experiment.joint a e z).toOuterMeasure
  apply le_trans (law.mono (s₂ := miss ∪ (hashes ∪ outside)) ?_)
  · apply le_trans (MeasureTheory.measure_union_le (μ := law) miss (hashes ∪ outside))
    exact add_le_add knowledge ((MeasureTheory.measure_union_le (μ := law) hashes outside).trans
      (add_le_add roots signatures))
  · rintro x ⟨mask, delivered, denied⟩
    let r := (record z).withBitmap mask
    have wrong : r.authority.WrongVote S c x.publicOutput :=
      ⟨delivered, fun auth => denied (r.endorsed budget cap auth)⟩
    rcases r.authority.account claim.experiment z x wrong with fail | hash | signature
    · exact Or.inl fail
    · exact Or.inr (Or.inl ⟨mask, hash⟩)
    · exact Or.inr (Or.inr ⟨mask, signature⟩)

theorem implementation {run : Verifier} (format : Format S)
    (correct : Refines S slice64 run)
    (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z)
    (budget : (record z).WithinBudget) (cap : (record z).BoundedCompromise) :
    (claim.experiment.run a z).toOuterMeasure {x | (record z).BadExecution run c x} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  simp only [SigningRecord.bad_iff _ format correct]
  exact h.endorsements a z scope budget cap

end BitmapAuthorisation

end FlatContract
