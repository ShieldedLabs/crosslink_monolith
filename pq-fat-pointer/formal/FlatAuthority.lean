module

public import FlatGoals
public import SignedQuorum

/-!
# From an extracted witness to a caller's authorisation claim

The existence of mathematical signatures does not tell the caller who
actually authorised a vote. This is a conditional composition theorem.
It separates the risk of missing extraction, a change in public output law,
a missing roster binding premise, and a valid extracted signature outside
the agreed authorisation set. There is no numerical security claim here.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

/-- The authoritative *external* record for one attempted vote.
    `allowed` represents positions with an authorisation for this exact
    vote, plus any positions the threat model lets the adversary control.
    The caller must justify this interpretation outside the verifier. -/
structure Authority where
  expected : Statement
  members : Roster expected
  root : rosterDigest members = expected.rosterRoot
  allowed : Finset (Fin expected.seats.val)

namespace Authority
variable (C : Authority) (S : System) (c : Config)

/-- The caller checks the exact public bytes *and* the certificate. -/
def Delivered (x : Submission) : Prop :=
  x.request.statement = C.expected.encode ∧ Accepts S c x.request

/-- The marked positions all belong to the external authorisation set.
    The authoritative members themselves satisfy the application rules. -/
def Authorised : Prop :=
  Admissible C.expected C.members ∧ C.expected.signers ⊆ C.allowed

def WrongVote (x : Submission) : Prop := C.Delivered S c x ∧ ¬ C.Authorised

/-- No claim about a key's behaviour follows from its presence in a roster.
    The threshold statement counts each allowed position once. -/
theorem Authorised.quorum (h : C.Authorised) :
    2 * totalStake C.members < 3 * (∑ i ∈ C.allowed, (C.members i).stake.val) := by
  have le : signedStake C.members ≤ ∑ i ∈ C.allowed, (C.members i).stake.val :=
    Finset.sum_le_sum_of_subset h.2
  exact h.1.quorum.trans_le (Nat.mul_le_mul_left _ le)

/-- Associate the precise extracted witness with the caller's statement.
    The opening is part of the joint law and cannot be chosen afterwards. -/
def Returned (x : Joint) (w : Witness C.expected) : Prop :=
  x.opening = some ⟨C.expected, w⟩ ∧ ValidFatPointer C.expected w

theorem returned_iff (x : Joint) :
    (∃ w, C.Returned x w) ↔ Opens C.expected.encode x.opening := by
  constructor
  · rintro ⟨w, hit, ok⟩
    exact ⟨⟨C.expected, w⟩, hit, rfl, ok⟩
  · rintro ⟨⟨s, w⟩, hit, same, ok⟩
    have e : C.expected = s := Statement.encode_injective same
    subst s
    exact ⟨w, hit, ok⟩

/-- An explicit local cryptographic obligation on these two actual trees. -/
def RosterException (x : Joint) : Prop :=
  C.Delivered S c x.publicOutput ∧ ∃ w, C.Returned x w ∧
    ¬ Commitment.BindingOn w.roster C.members

/-- An extracted signature for a marked position not allowed by the
    authoritative record. It must be the signature that was returned,
    on this vote and the externally supplied public key. -/
def SignatureException (x : Joint) : Prop :=
  C.Delivered S c x.publicOutput ∧ ∃ w, C.Returned x w ∧ w.roster = C.members ∧
    ∃ i ∈ C.expected.signers, i ∉ C.allowed ∧
      ∃ σ, w.signatureAt i = some σ ∧ Signed C.expected.vote (C.members i).key σ

variable {m : Model} {S : System} {c : Config} (E : Experiment m S c)

/-- Every bad delivery in a joint run is accounted for. A mathematical
    existence theorem for arbitrary signatures cannot replace this use
    of the extractor output. -/
theorem account (z : E.Auxiliary) (x : Joint) (bad : C.WrongVote S c x.publicOutput) :
    ExtractionFailure E .strict z x ∨ C.RosterException S c x ∨
      C.SignatureException S c x := by
  obtain ⟨delivered, no⟩ := bad
  by_cases opened : Opens x.publicOutput.request.statement x.opening
  · rw [delivered.1] at opened
    obtain ⟨w, hit⟩ := (returned_iff C x).mpr opened
    have ok := hit.2
    by_cases bound : Commitment.BindingOn w.roster C.members
    · have roster := bound.ordered (ok.commitment.trans C.root.symm)
      have miss : ¬ C.expected.signers ⊆ C.allowed := fun sub =>
        no ⟨roster ▸ ok.admission, sub⟩
      obtain ⟨i, marked, disallowed⟩ := Finset.not_subset.mp miss
      obtain ⟨σ, returned, signed⟩ := ok.signed i marked
      refine Or.inr (Or.inr ⟨delivered, w, hit, roster, i, marked, disallowed, σ, returned, ?_⟩)
      rwa [roster] at signed
    · exact Or.inr (Or.inl ⟨delivered, w, hit, bound⟩)
  · exact Or.inl ⟨delivered.2, fun h => h, opened⟩

/-- Per-run composition on exactly the same joint law. No independence
    between the four sources of error is assumed. -/
theorem bound {a : E.Program} {e : E.Extractor} {z : E.Auxiliary}
    {loss extract roster sig : ℝ≥0∞}
    (close : Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) loss)
    (knowledge : (E.joint a e z).toOuterMeasure {x | ExtractionFailure E .strict z x} ≤ extract)
    (roots : (E.joint a e z).toOuterMeasure {x | C.RosterException S c x} ≤ roster)
    (signatures : (E.joint a e z).toOuterMeasure {x | C.SignatureException S c x} ≤ sig) :
    (E.run a z).toOuterMeasure {x | C.WrongVote S c x} ≤ extract + (roster + sig) + loss := by
  apply (close {x | C.WrongVote S c x}).1.trans
  rw [PMF.toOuterMeasure_map_apply]
  apply add_le_add_left
  let miss := {x | ExtractionFailure E .strict z x}
  let hashes := {x | C.RosterException S c x}
  let outside := {x | C.SignatureException S c x}
  apply le_trans ((E.joint a e z).toOuterMeasure.mono
    (s₂ := miss ∪ (hashes ∪ outside)) (fun x bad => account C E z x bad))
  apply le_trans (MeasureTheory.measure_union_le (μ := (E.joint a e z).toOuterMeasure) miss (hashes ∪ outside))
  exact add_le_add knowledge ((MeasureTheory.measure_union_le (μ := (E.joint a e z).toOuterMeasure) hashes outside).trans
    (add_le_add roots signatures))

end Authority

/-- A stronger goal for review. One admissible extractor must meet all
    component bounds simultaneously. The auxiliary input fixes the external
    authorisation record before the public submission. -/
def AuthorisationGoal {m : Model} {S : System} {c : Config} (claim : Claim m S c)
    (record : claim.experiment.Auxiliary → Authority) (roster sig : ℝ≥0∞) : Prop :=
  let E := claim.experiment
  let B := claim.budget
  Live E B ∧ claim.extraction + (roster + sig) + claim.distribution < 1 ∧
    ∀ a, (∃ z, InScope E B a z) → ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) claim.distribution ∧
      (E.joint a e z).toOuterMeasure {x | ExtractionFailure E .strict z x} ≤ claim.extraction ∧
      (E.joint a e z).toOuterMeasure {x | (record z).RosterException S c x} ≤ roster ∧
      (E.joint a e z).toOuterMeasure {x | (record z).SignatureException S c x} ≤ sig

/-- The combined goal retains the strict knowledge obligation and its
    quantifier order, including when a valid certificate was copied. -/
theorem AuthorisationGoal.knowledge {m : Model} {S : System} {c : Config} {claim : Claim m S c}
    {record : claim.experiment.Auxiliary → Authority} {roster sig : ℝ≥0∞}
    (h : AuthorisationGoal claim record roster sig) :
    KnowledgeSoundness claim.experiment claim.budget .strict claim.extraction claim.distribution := by
  refine ⟨h.1, lt_of_le_of_lt (add_le_add_left le_self_add _) h.2.1, ?_⟩
  intro a live
  obtain ⟨e, works⟩ := h.2.2 a live
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost, close, knowledge, _⟩ := works z scope
  exact ⟨cost, close, knowledge⟩

theorem AuthorisationGoal.delivery {m : Model} {S : System} {c : Config} {claim : Claim m S c}
    {record : claim.experiment.Auxiliary → Authority} {roster sig : ℝ≥0∞}
    (h : AuthorisationGoal claim record roster sig)
    (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z) :
    (claim.experiment.run a z).toOuterMeasure {x | (record z).WrongVote S c x} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  obtain ⟨e, works⟩ := h.2.2 a ⟨z, scope⟩
  obtain ⟨_, close, knowledge, roots, signatures⟩ := works z scope
  exact Authority.bound (record z) claim.experiment close knowledge roots signatures

end FlatContract
