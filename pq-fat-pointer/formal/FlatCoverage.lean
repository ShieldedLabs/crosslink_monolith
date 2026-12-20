module

public import FlatMasks
public import FlatExecution

/-!
# Joint completeness and the scope of the two verifier goals

The **same** honest proof bytes must work with both implementations.
This section assumes a bounded, complete system and actual verifier
correspondence. It gives no construction of a compact proof system and
makes no statement about accepting arbitrary adversarial proofs.
-/
@[expose] public section
namespace FlatContract

open FlatSpec
open scoped ENNReal

namespace Execution

variable {S : System} {c : Config} {lean rust : Verifier}
  {obs : Config → Request → Resources} {scratch steps : Nat}
  (format : Format S) (correct : VerifierGoals S lean rust obs scratch steps)
include format correct

/-- The event is failure of either verifier on the same honestly generated
    output, including a failure to generate anything. No factor of two is
    lost when both programs implement the very same decision. -/
theorem joint_failure (cfg : Config) (s : Statement) (w : Witness s) :
    (proveBytes S cfg s w).toOuterMeasure
      {x | ¬ Success lean cfg s x ∨ ¬ Success rust cfg s x} =
      (proveBytes S cfg s w).toOuterMeasure {x | ¬ Successful S cfg s x} := by
  have same : {x | ¬ Success lean cfg s x ∨ ¬ Success rust cfg s x} =
      {x | ¬ Successful S cfg s x} := by
    ext x
    cases x with
    | none => simp [Success, Successful]
    | some p =>
      simp only [Set.mem_ofPred_eq, Success, Successful,
        accepted_iff format (correct.reference slice64), accepted_iff format correct.portable, or_self]
  rw [same]

variable {error : ℝ≥0∞} (complete : Complete S c error)
include complete

/-- Positive mass for one proof of the exact valid witness under an
    honest invocation. Neither verifier gets the witness as input. -/
theorem common {s : Statement} {w : Witness s} (valid : ValidFatPointer s w) :
    ∃ p, some p ∈ (proveBytes S c s w).support ∧ p.length ≤ 1048576 ∧
      Accepts S c ⟨s.encode, p⟩ ∧
      Accepted lean c ⟨s.encode, p⟩ ∧ Accepted rust c ⟨s.encode, p⟩ := by
  obtain ⟨p, produced, ok⟩ := complete.generates S c valid
  exact ⟨p, produced, ok.2.2.1.trans (format.bounded c ok.1).2, ok,
    (accepted_iff format (correct.reference slice64) ..).mpr ok,
    (accepted_iff format correct.portable ..).mpr ok⟩

/-- Equivalence for the language of honest issuances. `Issuable` requires
    an actual valid origin. Arbitrary accepted proofs are a separate
    security question, even when both programs return true. -/
theorem issuable_iff (st : Bytes) :
    (∃ data, Disclosed.check st data = true) ↔
      ∃ p, Issuable S c ⟨st, p⟩ ∧ Accepted lean c ⟨st, p⟩ ∧ Accepted rust c ⟨st, p⟩ := by
  rw [Disclosed.exists_iff]
  constructor
  · rintro ⟨s, rfl, w, valid⟩
    obtain ⟨p, generated, _, ok, both⟩ := common format correct complete valid
    exact ⟨p, ⟨s, w, rfl, valid, generated, ok⟩, both⟩
  · rintro ⟨p, origin, _⟩
    exact origin.trueBytes

/-- Include every admissible bitmap shape when the test roster is free.
    This is not permission to change the roster in a verification call. -/
theorem common_mask (s : Statement) :
    (∃ (t : Statement) (p : Bytes), t.vote = s.vote ∧ t.seats = s.seats ∧
      t.bitmap = s.bitmap ∧ Issuable S c ⟨t.encode, p⟩ ∧
      Accepted lean c ⟨t.encode, p⟩ ∧ Accepted rust c ⟨t.encode, p⟩) ↔
        ValidHeader s ∧ s.signers.Nonempty := by
  rw [← MaskExample.possible_iff]
  constructor
  · rintro ⟨t, p, v, n, mask, origin, _⟩
    obtain ⟨w, valid⟩ := (true_encode t).mp origin.trueBytes
    exact ⟨t, w, v, n, mask, valid⟩
  · rintro ⟨t, w, v, n, mask, valid⟩
    obtain ⟨p, generated, _, ok, both⟩ := common format correct complete valid
    exact ⟨t, p, v, n, mask, ⟨t, w, rfl, valid, generated, ok⟩, both⟩

end Execution

/-- A single consequence to audit across both adversary models, the
    prover and both verifier implementations. The format must enable
    at least one configuration. The two sets of security hypotheses refer
    to the very same enabled configuration in the same system.
    Authorisation and the provenance of signing records remain separate. -/
theorem ProtocolGoals.implementations {S : System} {generation : Config → ℝ≥0∞}
    {classic : ∀ cfg, Claim .classical S cfg} {quantum : ∀ cfg, Claim .quantum S cfg}
    {lean rust : Verifier} {obs : Config → Request → Resources} {scratch steps : Nat}
    (secure : ProtocolGoals S generation classic quantum)
    (correct : VerifierGoals S lean rust obs scratch steps) :
    (∃ c, S.enabled c) ∧ ∀ c, S.enabled c →
      (∀ s w, ValidFatPointer s w →
        (proveBytes S c s w).toOuterMeasure
          {x | ¬ Execution.Success lean c s x ∨ ¬ Execution.Success rust c s x} ≤ generation c) ∧
      (∀ run, run = lean ∨ run = rust →
        Execution.CompleteOn run S c (generation c) ∧
        Execution.Goals run (classic c) ∧ Execution.Goals run (quantum c)) := by
  refine ⟨secure.format.available, ?_⟩
  intro cfg on
  have complete := secure.complete cfg on
  constructor
  · intro s w valid
    rw [Execution.joint_failure secure.format correct]
    exact complete.2 s w valid
  · intro run which
    have refines : Refines S slice64 run := by
      rcases which with rfl | rfl
      · exact correct.reference _
      · exact correct.portable
    exact ⟨(Execution.complete_iff secure.format refines ..).mpr complete,
      (Execution.goals_iff secure.format refines ..).mpr (secure.classical cfg on),
      (Execution.goals_iff secure.format refines ..).mpr (secure.postQuantum cfg on)⟩

end FlatContract
