module

public import FlatPublic
public import FlatMessages

/-!
# The caller's observation and the extractor's exact opening

These implications concern a flat certificate, for either model. The
same extractor must cover the entire event of interest to the caller
at once. The external vote and roster are pinned. The bitmap can be
submitted with the certificate. Neither the record nor the extracted
witness is an input to the verifier. This file assumes the protocol,
implementation and signing-history premises explicitly.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {lean rust : Verifier}
  {observed : Config → Request → Resources} {scratch steps : Nat}

/-- Either implementation returns true and the public reader agrees
    with the expected vote, length and roster commitment. -/
def MessageOutput.AtCaller (r : MessageRecord) (lean rust : Verifier) (c : Config)
    (x : MessageOutput) : Prop :=
  let q := x.submission.request
  (∃ s, (Caller.submitted r.record.expected).read q.statement = some s) ∧
    (Execution.Accepted lean c q ∨ Execution.Accepted rust c q)

/-- The lifetime guard can be imposed on the originally observed event.
    Transferring it along with the event avoids assuming it holds for
    all outcomes of the joint law. -/
def MessageOutput.Safe (r : MessageRecord) (x : MessageOutput) : Prop :=
  (r.record.appendUses x.erase.events).WithinBudget

namespace MessageJoint
variable (r : MessageRecord) (x : MessageJoint)

/-- Removing the detail of a signing action cannot convert either a
    different vote or a non-vote use into this endorsement. -/
theorem recorded (k : Octets 48) (v : Vote) :
    SigningAction.vote k v ∈ x.history r ↔
      SigningUse.endorsements k v ∈ (r.record.appendUses x.erase.events).uses := by
  rw [← preserve]
  constructor
  · intro hit
    exact List.mem_map_of_mem (f := SigningAction.erase) hit
  · intro hit
    obtain ⟨u, prior, eq⟩ := List.mem_map.mp hit
    cases u with
    | other k' b => simp [SigningAction.erase, SigningUse.endorsements] at eq
    | vote k' v' =>
      obtain ⟨rfl, rfl⟩ := SigningUse.exact_vote.mp eq
      exact prior

/-- A single joint outcome includes the same submission, both positive
    decisions and the exact returned opening. The disclosed checker
    accepts that opening and its roster equals the external roster.
    Every uncompromised selected key has an actual vote event in the
    detailed log. Endorsed also requires over a third of stake outside
    the compromise set and an explicit lifetime bound. -/
def Accounted (lean rust : Verifier) (c : Config) : Prop :=
  let q := x.value.publicOutput.request
  Execution.Accepted lean c q ∧ Execution.Accepted rust c q ∧
  ∃ mask,
    let active := (r.record.appendUses x.erase.events).withBitmap mask
    q.statement = active.expected.encode ∧
    (Caller.submitted r.record.expected).read q.statement = some active.expected ∧
    active.WithinBudget ∧ active.Endorsed ∧
    (∀ i ∈ active.accountable,
      SigningAction.vote (active.members i).key active.expected.vote ∈ x.history r) ∧
    ∃ w : Witness active.expected, x.value.opening = some ⟨active.expected, w⟩ ∧
      w.roster = active.members ∧ ValidFatPointer active.expected w ∧
      Disclosed.check q.statement (Opening.mk active.expected w).batch = true

theorem account (format : Format S)
    (correct : VerifierGoals S lean rust observed scratch steps)
    (E : Experiment m S c) (z : E.Auxiliary)
    (cap : r.record.BoundedCompromise) (accepted : x.observe.AtCaller r lean rust c)
    (safe : x.observe.Safe r) :
    x.Accounted r lean rust c ∨
      ExtractionFailure E .strict z x.value ∨
      x.erase.RosterException r.record S c ∨ x.erase.SignatureException r.record S c := by
  obtain ⟨⟨s, pinned⟩, answer⟩ := accepted
  have ok : Accepts S c x.value.publicOutput.request := by
    rcases answer with left | right
    · exact (Execution.accepted_iff format (correct.reference slice64) ..).mp left
    · exact (Execution.accepted_iff format correct.portable ..).mp right
  obtain ⟨mask, delivered, _⟩ :=
    (Caller.bitmap_iff r.record (S := S) (c := c) x.value.publicOutput).mp ⟨s, pinned, ok⟩
  let active := (r.record.appendUses x.erase.events).withBitmap mask
  have bytes : x.value.publicOutput.request.statement = active.expected.encode := delivered.1
  by_cases opened : Opens x.value.publicOutput.request.statement x.value.opening
  · rw [bytes] at opened
    obtain ⟨w, returned⟩ := (active.authority.returned_iff x.value).mpr opened
    have valid : ValidFatPointer active.expected w := returned.2
    by_cases binding : Commitment.BindingOn w.roster active.members
    · have same := binding.ordered (valid.commitment.trans active.root.symm)
      by_cases endorsed : active.Endorsed
      · left
        refine ⟨(Execution.accepted_iff format (correct.reference slice64) ..).mpr ok,
          (Execution.accepted_iff format correct.portable ..).mpr ok,
          mask, bytes, ?_, safe, endorsed, ?_, w, returned.1, same, valid, ?_⟩
        · exact ((Caller.submitted r.record.expected).accepted_iff active.expected
            (S := S) (c := c) _ |>.mpr ⟨bytes, (Caller.submitted_iff ..).mpr ⟨rfl, rfl, rfl⟩, ok⟩).1
        · intro i marked
          exact (x.recorded r _ _).mpr (endorsed.2.2 i marked).2.1
        · rw [bytes]
          exact (Opening.valid_iff ⟨active.expected, w⟩).mpr valid
      · right
        exact x.erase.account r.record S c E z cap ⟨safe, mask, delivered, endorsed⟩
    · exact Or.inr (Or.inr (Or.inl ⟨mask, delivered, w, returned, binding⟩))
  · exact Or.inr (Or.inl ⟨ok, id, opened⟩)

end MessageJoint

/-- An observation has a submitted bitmap whose exact statement is
    backed by the authoritative roster and detailed vote record. The
    record is external, even on a successful observed execution. -/
def MessageOutput.Attested (r : MessageRecord) (x : MessageOutput) : Prop :=
  ∃ mask,
    let active := (r.record.appendUses x.erase.events).withBitmap mask
    x.submission.request.statement = active.expected.encode ∧
    active.WithinBudget ∧ active.Endorsed ∧
    ∀ i ∈ active.accountable,
      SigningAction.vote (active.members i).key active.expected.vote ∈ r.initial ++ x.events

theorem MessageJoint.attested {r : MessageRecord} {x : MessageJoint}
    (ok : x.Accounted r lean rust c) : x.observe.Attested r := by
  obtain ⟨_, _, mask, bytes, _, within, endorsed, signed, _⟩ := ok
  exact ⟨mask, bytes, within, endorsed, signed⟩

/-- A failed endorsement for either implementation counts only once.
    The event also includes the caller's actual statement check. -/
def MessageOutput.Unattested (r : MessageRecord) (lean rust : Verifier) (c : Config)
    (x : MessageOutput) : Prop :=
  x.AtCaller r lean rust c ∧ ¬ x.Attested r

namespace MessageAuthorisation
variable {claim : Claim m S c} {log : MessageLog claim.experiment}
  {record : claim.experiment.Auxiliary → MessageRecord} {roster : ℝ≥0∞}
  {errors : MessageErrors} (h : MessageAuthorisation claim log record roster errors)
  (format : Format S) (correct : VerifierGoals S lean rust observed scratch steps)
include h format correct

/-- Every set of accepted observations is covered by the same extractor.
    This includes sets selected by the bitmap, the proof, or the signing
    history. The error is charged once, regardless of the number of masks,
    signers or verifier implementations. No term is assigned a value here. -/
theorem events (a : claim.experiment.Program)
    (active : ∃ z, InScope claim.experiment claim.budget a z) :
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      MessageClose (log.run a z) (log.joint a e z) claim.distribution ∧
      ((record z).record.BoundedCompromise →
      ∀ event : Set MessageOutput,
        (∀ x ∈ event, x.AtCaller (record z) lean rust c) →
        (∀ x ∈ (log.run a z).support, x ∈ event → x.Safe (record z)) →
        (log.run a z).toOuterMeasure event ≤
          (log.joint a e z).toOuterMeasure
            {x | x.observe ∈ event ∧ x.Accounted (record z) lean rust c} +
          (claim.extraction + (roster + errors.total)) + claim.distribution) := by
  obtain ⟨e, works⟩ := h.extract a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, extract, roots, sig⟩ := works z scope
  refine ⟨cost, close, ?_⟩
  intro cap event accepted safe
  let test := {x | x ∈ event ∧ x.Safe (record z)}
  have restrict : (log.run a z).toOuterMeasure event ≤ (log.run a z).toOuterMeasure test := by
    apply PMF.toOuterMeasure_mono
    exact fun x ⟨ok, ran⟩ => ⟨ok, safe x ran ok⟩
  apply restrict.trans ((close test).1.trans ?_)
  apply add_le_add_left
  let accounted := {x : MessageJoint | x.observe ∈ event ∧ x.Accounted (record z) lean rust c}
  let missing := {x : MessageJoint | ExtractionFailure claim.experiment .strict z x.value}
  let changed := {x : MessageJoint | x.erase.RosterException (record z).record S c}
  let denied := {x : MessageJoint | x.erase.SignatureException (record z).record S c}
  let μ := (log.joint a e z).toOuterMeasure
  have signatures := MessageJoint.combine _ _ _ _ sig
  rw [PMF.toOuterMeasure_map_apply] at signatures
  rw [← log.jointLaw, PMF.toOuterMeasure_map_apply] at extract
  have exceptions : μ (missing ∪ (changed ∪ denied)) ≤
      claim.extraction + (roster + errors.total) :=
    (MeasureTheory.measure_union_le (μ := μ) missing (changed ∪ denied)).trans
      (add_le_add extract ((MeasureTheory.measure_union_le (μ := μ) changed denied).trans
        (add_le_add roots signatures)))
  apply le_trans (μ.mono (s₂ := accounted ∪ (missing ∪ (changed ∪ denied))) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) accounted _).trans
      (add_le_add le_rfl exceptions)
  · rintro x ⟨hit, within⟩
    rcases x.account (record z) format correct claim.experiment z cap
      (accepted _ hit) within with ok | failed
    · exact Or.inl ⟨hit, ok⟩
    · exact Or.inr failed

/-- If an accepted event is more likely than the entire error allowance,
    some joint outcome must exhibit that event together with the actual
    opening and its endorsements. Reservation suffices for the lifetime
    hypothesis on the real execution, even if signing continues. -/
theorem frequent (a : claim.experiment.Program)
    (active : ∃ z, InScope claim.experiment claim.budget a z) :
    ∃ e, ∀ z, InScope claim.experiment claim.budget a z →
      (claim.experiment.jointCost a e z).fits claim.budget.extractor ∧
      ((record z).record.BoundedCompromise →
       (record z).record.Reserved claim.budget.adversary.signingQueries →
       ∀ event : Set MessageOutput,
         (∀ x ∈ event, x.AtCaller (record z) lean rust c) →
         claim.extraction + (roster + errors.total) + claim.distribution <
           (log.run a z).toOuterMeasure event →
         ∃ x ∈ (log.joint a e z).support,
           x.observe ∈ event ∧ x.Accounted (record z) lean rust c) := by
  obtain ⟨e, works⟩ := h.events format correct a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, _, bound⟩ := works z scope
  refine ⟨cost, ?_⟩
  intro cap reserve event accepted often
  have safe : ∀ x ∈ (log.run a z).support, x ∈ event → x.Safe (record z) := by
    intro x ran _
    apply (record z).record.within_of_reserved reserve
    simpa only [MessageOutput.erase, List.length_map] using
      (log.publicCost a z x ran).trans scope.2.2.2.2.1
  have le := bound cap event accepted safe
  by_contra absent
  have zero : (log.joint a e z).toOuterMeasure
      {x | x.observe ∈ event ∧ x.Accounted (record z) lean rust c} = 0 := by
    apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
    apply Set.disjoint_left.mpr
    exact fun x support ok => absent ⟨x, support, ok⟩
  rw [zero, zero_add] at le
  exact (not_lt.mpr le) often

/-- Charge the combined error once for the actual unendorsed outputs
    of either verifier, including the case of a submitted bitmap. -/
theorem unattested (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z)
    (cap : (record z).record.BoundedCompromise)
    (reserve : (record z).record.Reserved claim.budget.adversary.signingQueries) :
    (log.run a z).toOuterMeasure
        {x | x.Unattested (record z) lean rust c} ≤
        claim.extraction + (roster + errors.total) + claim.distribution := by
  obtain ⟨e, works⟩ := h.events format correct a ⟨z, scope⟩
  let failed := {x : MessageOutput | x.Unattested (record z) lean rust c}
  have le := (works z scope).2.2 cap failed (fun _ h => h.1) (by
    intro x ran _
    apply (record z).record.within_of_reserved reserve
    simpa only [MessageOutput.erase, List.length_map] using
      (log.publicCost a z x ran).trans scope.2.2.2.2.1)
  have empty : {x : MessageJoint | x.observe ∈ failed ∧ x.Accounted (record z) lean rust c}
      = ∅ := by
    ext x
    exact iff_of_false (fun ⟨bad, ok⟩ => bad.2
      (MessageJoint.attested (x := x) (r := record z) (c := c) (lean := lean) (rust := rust) ok)) id
  simpa only [empty, MeasureTheory.measure_empty, zero_add] using le

end MessageAuthorisation
end FlatContract
