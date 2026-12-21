module

public import FlatIssuedRecord

/-!
# M3-08. One error bound for either verifier

Split the *observed* failures by exact prior membership. Charge earlier
roster and signature failures on the observed law. Charge extractor
failure and its roster and message obligations on one joint law only
for the remaining observations. These are conditional implications.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {lean rust : Verifier}
  {observed : Config → Request → Resources} {scratch steps : Nat}

structure Errors where
  earlierRoster : ℝ≥0∞
  earlierSignature : ℝ≥0∞
  roster : ℝ≥0∞
  messages : MessageErrors

def Errors.earlier (b : Errors) := b.earlierRoster + b.earlierSignature

def Errors.fresh (b : Errors) (p : Profile m S c) :=
  p.claim.extraction + (b.roster + b.messages.total) + p.claim.distribution

/-- As in the strict study, the message law must preserve the real
    signing events as well as the pair. Bounds are simultaneous across
    bitmaps. Earlier errors must now be addressed separately. -/
structure Authorisation (p : Profile m S c) (log : MessageLog p.claim.experiment)
    (record : p.claim.experiment.Auxiliary → MessageRecord) (b : Errors) : Prop where
  provenance : p.setup.Faithful
  live : Live p.claim.experiment p.claim.budget
  nontrivial : b.earlier + b.fresh p < 1
  prior : ∀ a z, InScope p.claim.experiment p.claim.budget a z →
    (log.run a z).toOuterMeasure
      {x | p.setup.EarlierRoster z (record z) x.submission.request} ≤ b.earlierRoster ∧
    (log.run a z).toOuterMeasure
      {x | p.setup.EarlierSignature z (record z) x.submission.request} ≤ b.earlierSignature
  extract : ∀ a, (∃ z, InScope p.claim.experiment p.claim.budget a z) →
    ∃ e, ∀ z, InScope p.claim.experiment p.claim.budget a z →
      (p.claim.experiment.jointCost a e z).fits p.claim.budget.extractor ∧
      MessageClose (log.run a z) (log.joint a e z) p.claim.distribution ∧
      (p.claim.experiment.joint a e z).toOuterMeasure
        {x | ExtractionFailure p.claim.experiment .issuedOnly z x} ≤ p.claim.extraction ∧
      (log.joint a e z).toOuterMeasure
        {x | x.erase.RosterException (record z).record S c} ≤ b.roster ∧
      MessageJoint.Bounded (record z) S c (log.joint a e z) b.messages

namespace Authorisation
variable {p : Profile m S c} {log : MessageLog p.claim.experiment}
  {record : p.claim.experiment.Auxiliary → MessageRecord} {b : Errors}
  (h : Authorisation p log record b)
include h

/-- The very extractor used for authorisation suffices for the knowledge
    obligation. No second choice depending on the event or input. -/
theorem knowledge : KnowledgeSoundness p.claim.experiment p.claim.budget .issuedOnly
    p.claim.extraction p.claim.distribution := by
  refine ⟨h.live, lt_of_le_of_lt ?_ h.nontrivial, ?_⟩
  · exact le_trans (add_le_add le_self_add le_rfl) le_add_self
  intro a live
  obtain ⟨e, works⟩ := h.extract a live
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, extract, _⟩ := works z scope
  exact ⟨cost, close.project.project, extract⟩

theorem secure
    (sound : ComputationalSoundness p.claim.experiment p.claim.budget p.claim.soundness)
    (bound : StatementBinding p.claim.experiment p.claim.budget p.claim.binding) :
    Secure p := ⟨h.provenance, sound, bound, h.knowledge⟩

variable (format : Format S) (correct : VerifierGoals S lean rust observed scratch steps)
include format correct

/-- Keep the safety guard on the observed event when changing laws.
    Failure of either implementation counts once. -/
theorem fresh (a : p.claim.experiment.Program) (z : p.claim.experiment.Auxiliary)
    (scope : InScope p.claim.experiment p.claim.budget a z)
    (cap : (record z).record.BoundedCompromise) :
    (log.run a z).toOuterMeasure
      {x | x.Unattested (record z) lean rust c ∧ x.Safe (record z) ∧
        x.submission.request ∉ p.claim.experiment.history z} ≤ b.fresh p := by
  obtain ⟨e, works⟩ := h.extract a ⟨z, scope⟩
  obtain ⟨_, close, extract, roots, sig⟩ := works z scope
  let bad := {x : MessageOutput | x.Unattested (record z) lean rust c ∧ x.Safe (record z) ∧
    x.submission.request ∉ p.claim.experiment.history z}
  apply (close bad).1.trans
  apply add_le_add_left
  let missing := {x : MessageJoint | ExtractionFailure p.claim.experiment .issuedOnly z x.value}
  let changed := {x : MessageJoint | x.erase.RosterException (record z).record S c}
  let denied := {x : MessageJoint | x.erase.SignatureException (record z).record S c}
  let μ := (log.joint a e z).toOuterMeasure
  have signatures := MessageJoint.combine _ _ _ _ sig
  rw [PMF.toOuterMeasure_map_apply] at signatures
  rw [← log.jointLaw, PMF.toOuterMeasure_map_apply] at extract
  apply le_trans (μ.mono (s₂ := missing ∪ (changed ∪ denied)) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) missing (changed ∪ denied)).trans
      (add_le_add extract ((MeasureTheory.measure_union_le (μ := μ) changed denied).trans
        (add_le_add roots signatures)))
  · rintro x ⟨⟨accepted, absent⟩, safe, miss⟩
    rcases x.account (record z) format correct p.claim.experiment z cap accepted safe with
      ok | failed | other
    · exact (absent (MessageJoint.attested (x := x) (r := record z) (c := c)
        (lean := lean) (rust := rust) ok)).elim
    · exact Or.inl ((failure_iff ..).mpr ⟨failed, miss⟩)
    · exact Or.inr other

/-- Earlier faults are charged on the actual execution. In particular,
    no extraction or change of distribution is assumed on a prior pair. -/
theorem unattested (a : p.claim.experiment.Program) (z : p.claim.experiment.Auxiliary)
    (scope : InScope p.claim.experiment p.claim.budget a z)
    (cap : (record z).record.BoundedCompromise)
    (reserve : (record z).record.Reserved p.claim.budget.adversary.signingQueries) :
    (log.run a z).toOuterMeasure {x | x.Unattested (record z) lean rust c} ≤
      b.earlier + b.fresh p := by
  let roots := {x : MessageOutput | p.setup.EarlierRoster z (record z) x.submission.request}
  let sig := {x : MessageOutput | p.setup.EarlierSignature z (record z) x.submission.request}
  let new := {x : MessageOutput | x.Unattested (record z) lean rust c ∧ x.Safe (record z) ∧
    x.submission.request ∉ p.claim.experiment.history z}
  let μ := (log.run a z).toOuterMeasure
  obtain ⟨rootBound, sigBound⟩ := h.prior a z scope
  have old : μ (roots ∪ sig) ≤ b.earlier :=
    (MeasureTheory.measure_union_le (μ := μ) roots sig).trans (add_le_add rootBound sigBound)
  apply le_trans _ ((MeasureTheory.measure_union_le (μ := μ) (roots ∪ sig) new).trans
    (add_le_add old (h.fresh format correct a z scope cap)))
  apply PMF.toOuterMeasure_mono
  rintro x ⟨bad, ran⟩
  have safe : x.Safe (record z) := by
    apply (record z).record.within_of_reserved reserve
    simpa only [MessageOutput.erase, List.length_map] using
      (log.publicCost a z x ran).trans scope.2.2.2.2.1
  by_cases prior : Prior p.claim.experiment .issuedOnly z x.submission.request
  · have ok := p.setup.account h.provenance format correct prior cap bad.1 safe
    exact Or.inl (ok.2.2.resolve_left bad.2)
  · exact Or.inr ⟨bad, safe, prior⟩

end Authorisation
end FlatIssued
