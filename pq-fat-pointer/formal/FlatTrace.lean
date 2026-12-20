module

public import FlatExistence
public import SignatureTrace

/-!
# A complete application witness with disclosed BLAKE3 constraints

This plan sees the ordered roster and all raw signatures. It calculates
the vote identity and roster digest once, then runs one ordered 561-call
signature plan per supplied signature. Non-hash operations use their Lean
definitions. The plan does not specify a polynomial proof, a commitment to
rows, or a verifier of succinct certificates.
-/

@[expose] public section
namespace FlatTrace
open FlatSpec HashTranscript
variable (s : Statement) (w : Witness s)

def slot (id : Digest) (i : Fin s.seats.val) : Plan Bool :=
  match w.signatureAt i with
  | none => .done (!s.selected i.val)
  | some sig =>
    let key := (w.roster i).key
    (SignatureTrace.program id key sig).map fun root =>
      s.selected i.val && SignatureSpec.compareRoot root (SignatureSpec.publicRoot key)

theorem slot_eval (i : Fin s.seats.val) :
    (slot s w s.vote.identity i).eval = checkSlot s w i := by
  apply Bool.eq_iff_iff.mpr
  rw [checkSlot_iff]
  unfold SignatureAt slot
  cases w.signatureAt i <;>
    simp only [Plan.eval_done, Bool.not_eq_true', Plan.eval_map, SignatureTrace.program_eval,
      Bool.and_eq_true, SignatureSpec.compareRoot_iff, Signed]

def program : Plan Bool :=
  (ApplicationTrace.identity s.vote).bind fun id =>
  (ApplicationTrace.roster w.roster).bind fun root =>
  (Plan.table (slot s w id)).map fun verified =>
    checkAdmission s w.roster && decide (root = s.rosterRoot) &&
    (List.finRange s.seats.val).all verified

theorem program_eval : (program s w).eval = checkWitness s w := by
  simp only [program, Plan.eval_bind, Plan.eval_map, Plan.eval_table,
    ApplicationTrace.identity_eval, ApplicationTrace.roster_eval, slot_eval, checkWitness]

/-- Both the input constraint and the computed answer of every row matter.
    Missing or additional rows cannot satisfy the same witness. -/
theorem constraints_iff (rs : List Row) :
    (program s w).Checks rs true ↔ rs = (program s w).rows ∧ ValidFatPointer s w := by
  rw [Plan.checks_iff, program_eval, eq_comm (a := true), checkWitness_iff]

theorem valid_iff : (∃ rs, (program s w).Checks rs true) ↔ ValidFatPointer s w := by
  simp [constraints_iff]

theorem unique_iff : (∃! rs, (program s w).Checks rs true) ↔ ValidFatPointer s w := by
  constructor
  · rintro ⟨rs, checked, _⟩
    exact ((constraints_iff ..).mp checked).2
  · intro valid
    exact ⟨(program s w).rows, (constraints_iff ..).mpr ⟨rfl, valid⟩,
      fun rs checked => ((constraints_iff ..).mp checked).1⟩

theorem signature_cost (ok : ValidFatPointer s w) (id : Digest) :
    (Plan.table (slot s w id)).cost = 561 * s.signers.card := by
  rw [Plan.cost_table, Nat.mul_comm]
  have const : (∑ _i ∈ s.signers, 561 : Nat) = s.signers.card * 561 :=
    Finset.sum_const_nat fun _ _ => rfl
  rw [← const, Statement.signers, Finset.sum_filter]
  refine Finset.sum_congr rfl fun i _ => ?_
  have selected := ok.selected_iff i
  simp only [Statement.signers, Finset.mem_filter, Finset.mem_univ, true_and] at selected
  rw [if_congr selected rfl rfl]
  unfold slot
  cases w.signatureAt i <;> simp only [Option.isSome_none, Option.isSome_some, Bool.false_eq_true,
    ite_false, ite_true, Plan.cost_done, Plan.cost_map, SignatureTrace.cost]

/-- This counts the mathematical reference expansion. The flat engine
    hashes some of these values outside its compression argument. -/
theorem calls (ok : ValidFatPointer s w) :
    (program s w).cost =
      3 + (2 + s.seats.val + (2 ^ Nat.clog 2 s.seats.val - 1)) + 561 * s.signers.card := by
  simp only [program, Plan.cost_bind, Plan.cost_map, signature_cost s w ok,
    ApplicationTrace.identity_cost, ApplicationTrace.roster_cost, Nat.add_assoc]

theorem full {rs : List Row} (ok : (program s w).Checks rs true)
    (size : s.seats.val = 1024) (signers : s.signers.card = 1024) :
    rs.length = 576516 := by
  have valid := ((constraints_iff ..).mp ok).2
  have depth : Nat.clog 2 1024 = 10 := Nat.clog_pow 2 10 (by decide)
  rw [Plan.length_of_checks ok, calls s w valid, signers, size, depth]
  decide

/-- The exact count is attained, with genuine mathematical signatures.
    This proof constructs the sequence by existence and never relies on a
    compiled program or a fixture to attest any of its checks. -/
theorem full_nonempty :
    ∃ (st : Statement) (witness : Witness st) (rs : List Row),
      st.seats.val = 1024 ∧ st.signers.card = 1024 ∧
      (program st witness).Checks rs true ∧ rs.length = 576516 := by
  obtain ⟨st, witness, size, card, ok⟩ := valid_nonempty
  obtain ⟨rs, checks⟩ := (valid_iff st witness).mpr ((checkWitness_iff ..).mp ok)
  exact ⟨st, witness, rs, size, card, checks, full st witness checks size card⟩

end FlatTrace
