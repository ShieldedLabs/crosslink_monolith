module
public import PathStep.Path
@[expose] public section
namespace PathStep

/-- The two concrete path base expressions have room for all counter bits.
These lemmas take the already-decoded digits and ranks as natural numbers. -/
theorem fors_base (ht t : Nat) (hi : ht < 2^30) (htree : t < 16) :
    (6 <<< 54 ||| ht <<< 19 ||| t <<< 15) = 6*2^54 + ht*2^19 + t*2^15 ∧
    2^15 ∣ (6*2^54 + ht*2^19 + t*2^15) ∧
    6*2^54 + ht*2^19 + t*2^15 < 2^64 := by
  have h1 : 2^54 ∣ 6*2^54 := dvd_mul_left _ _
  have h2 : 2^19 ∣ 6*2^54 + ht*2^19 :=
    Nat.dvd_add (dvd_trans (by decide : 2^19 ∣ 2^54) h1) (dvd_mul_left _ _)
  simp only [Nat.shiftLeft_eq]
  rw [high_low _ _ _ h1 (by omega),high_low _ _ _ h2 (by omega)]
  exact ⟨rfl,Nat.dvd_add (dvd_trans (by decide : 2^15 ∣ 2^19) h2)
    (dvd_mul_left _ _),by omega⟩

theorem tree_base (level rem : Nat) (hl : level < 3) (hr : rem < 2^22) :
    (11 <<< 54 ||| level <<< 40 ||| rem <<< 18) = 11*2^54 + level*2^40 + rem*2^18 ∧
    2^18 ∣ (11*2^54 + level*2^40 + rem*2^18) ∧
    11*2^54 + level*2^40 + rem*2^18 < 2^64 := by
  have h1 : 2^54 ∣ 11*2^54 := dvd_mul_left _ _
  have h2 : 2^40 ∣ 11*2^54 + level*2^40 :=
    Nat.dvd_add (dvd_trans (by decide : 2^40 ∣ 2^54) h1) (dvd_mul_left _ _)
  simp only [Nat.shiftLeft_eq]
  rw [high_low _ _ _ h1 (by omega),high_low _ _ _ h2 (by omega)]
  exact ⟨rfl,Nat.dvd_add (dvd_trans (by decide : 2^18 ∣ 2^40) h2)
    (dvd_mul_left _ _),by omega⟩
end PathStep
