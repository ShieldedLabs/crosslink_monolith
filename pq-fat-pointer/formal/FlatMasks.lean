module

public import FlatExistence
public import FlatContract

/-!
# Signed examples for every nonempty, in-range selection

Here the example constructor is free to choose the roster, its weights
and hence its root. It never changes the vote, number of positions or
bitmap. This is an existence result across possible *test rosters*. The
caller in a real verification must pin the authoritative root independently.
-/
@[expose] public section
namespace FlatSpec
open FlatContract SignatureSpec.Signing

namespace MaskExample
variable (s : Statement) (weight : Unsigned 4)

/-- The mathematical example keys come from `sample`. Give each selected
    position the indicated weight, and every other position one unit. -/
def materials : Materials s.seats :=
  { sample s.seats with weight := fun i => if i ∈ s.signers then weight else 1 }

def statement := (materials s weight).statement s.vote s.bitmap

def witness : Witness (statement s weight) := (materials s weight).witness s.vote s.bitmap

theorem fixed_fields :
    (statement s weight).vote = s.vote ∧ (statement s weight).seats = s.seats ∧
    (statement s weight).bitmap = s.bitmap := ⟨rfl, rfl, rfl⟩

theorem distinct :
    Function.Injective fun i => ((materials s weight).roster i).key := by
  apply Materials.distinct
  intro i j eq
  simp only [materials, sample, (seed_parts _ _).2] at eq
  exact congrArg Prod.fst (samplePart_injective _ eq)

theorem selected_sum :
    signedStake (s := s) (materials s weight).roster = s.signers.card * weight.val := by
  unfold signedStake
  rw [Finset.sum_congr (s₂ := s.signers) (g := fun _ => weight.val) rfl]
  · simp
  · intro i hi
    simp [Materials.roster, materials, hi]

theorem unselected_sum :
    (∑ i ∈ Finset.univ \ s.signers, ((materials s weight).roster i).stake.val) =
      s.seats.val - s.signers.card := by
  rw [Finset.sum_congr (s₂ := Finset.univ \ s.signers) (g := fun _ => (1 : Nat)) rfl]
  · simp [Finset.card_sdiff_of_subset (Finset.subset_univ _)]
  · intro i hi
    have miss := (Finset.mem_sdiff.mp hi).2
    simp [Materials.roster, materials, miss]

theorem total :
    totalStake (s := s) (materials s weight).roster =
      s.signers.card * weight.val + (s.seats.val - s.signers.card) := by
  rw [← selected_sum s weight, ← unselected_sum s weight]
  have same := Finset.sum_inter_add_sum_sdiff Finset.univ s.signers
    (fun i => ((materials s weight).roster i).stake.val)
  rw [Finset.univ_inter] at same
  exact same.symm

/-- The exact threshold for this entire family of honestly signed votes. -/
theorem valid_iff (positive : 0 < weight.val) :
    ValidFatPointer (statement s weight) (witness s weight) ↔
      ValidHeader s ∧ 2 * (s.seats.val - s.signers.card) < s.signers.card * weight.val := by
  have gate : 2 * totalStake (s := s) (materials s weight).roster <
      3 * signedStake (s := s) (materials s weight).roster ↔
      2 * (s.seats.val - s.signers.card) < s.signers.card * weight.val := by
    rw [total, selected_sum]
    omega
  unfold witness statement
  rw [Materials.valid_iff]
  constructor
  · exact fun h => ⟨⟨h.vote, h.size.1, h.size.2, h.highBits⟩, gate.mp h.quorum⟩
  · rintro ⟨⟨vote, lo, hi, clean⟩, enough⟩
    refine ⟨vote, ⟨lo, hi⟩, clean, ?_, distinct s weight, gate.mpr enough⟩
    change ∀ i : Fin s.seats.val, 0 < (if i ∈ s.signers then weight else (1 : Unsigned 4)).val
    intro i
    split
    · exact positive
    · decide

/-- A single selected key at any index of a 1,024-member example can
    be exactly on the boundary, or one stake unit above it. The two
    examples have different weight assignments and recomputed roots. -/
theorem one_of_1024 (ok : ValidHeader s) (size : s.seats.val = 1024)
    (one : s.signers.card = 1) :
    ¬ ValidFatPointer (statement s 2046) (witness s 2046) ∧
      ValidFatPointer (statement s 2047) (witness s 2047) := by
  rw [valid_iff _ _ (by decide), valid_iff _ _ (by decide), one, size]
  exact ⟨fun h => (by decide : ¬ 2 * (1024 - 1) < 1 * (2046 : Unsigned 4).val) h.2,
    ok, by decide⟩

/-- All representable nonempty selections can meet quorum on *some*
    properly weighted roster. The original root is not held fixed. -/
theorem possible_iff :
    (∃ (t : Statement) (w : Witness t), t.vote = s.vote ∧ t.seats = s.seats ∧
      t.bitmap = s.bitmap ∧ ValidFatPointer t w) ↔ ValidHeader s ∧ s.signers.Nonempty := by
  constructor
  · rintro ⟨t, w, vote, count, mask, valid⟩
    have header := header_of_valid valid
    have marked := valid.admission.signers_nonempty
    cases s
    cases t
    simp only [ValidHeader, Statement.signers, Statement.selected] at *
    subst_vars
    exact ⟨header, marked⟩
  · rintro ⟨ok, selected⟩
    refine ⟨statement s 2047, witness s 2047, rfl, rfl, rfl, ?_⟩
    apply (valid_iff _ _ (by decide)).mpr
    refine ⟨ok, ?_⟩
    have := Finset.card_pos.mpr selected
    have := ok.2.2.1
    have val : (2047 : Unsigned 4).val = 2047 := by decide
    rw [val]
    omega

end MaskExample

end FlatSpec
