module
public import QuadStep.Correct
@[expose] public section
namespace QuadStep

theorem fors_base (ht : Nat) (h : ht < 2^30) :
    (7 <<< 54 ||| ht <<< 4) = 7*2^54 + ht*16 ∧
    2^(2+2) ∣ (7*2^54 + ht*16) ∧
    7*2^54 + ht*16 < 2^64 := by
  have h1 : 2^54 ∣ 7*2^54 := dvd_mul_left _ _
  simp only [Nat.shiftLeft_eq]
  rw [PathStep.high_low _ _ _ h1 (by omega)]
  exact ⟨rfl,Nat.dvd_add (by decide) (dvd_mul_left _ _),by omega⟩

theorem tree_base (l rem leaf : Nat) (hl : l < 3) (hr : rem < 2^22) (hn : leaf < 2^14) :
    (10 <<< 54 ||| l <<< 42 ||| rem <<< 20 ||| leaf <<< 6) =
      10*2^54 + l*2^42 + rem*2^20 + leaf*64 ∧
    2^(4+2) ∣ (10*2^54 + l*2^42 + rem*2^20 + leaf*64) ∧
    10*2^54 + l*2^42 + rem*2^20 + leaf*64 < 2^64 := by
  have h1 : 2^54 ∣ 10*2^54 := dvd_mul_left _ _
  have h2 : 2^42 ∣ 10*2^54 + l*2^42 :=
    Nat.dvd_add (by decide) (dvd_mul_left _ _)
  have h3 : 2^20 ∣ 10*2^54 + l*2^42 + rem*2^20 :=
    Nat.dvd_add (dvd_trans (by decide : 2^20 ∣ 2^42) h2) (dvd_mul_left _ _)
  simp only [Nat.shiftLeft_eq]
  rw [PathStep.high_low _ _ _ h1 (by omega),PathStep.high_low _ _ _ h2 (by omega),
    PathStep.high_low _ _ _ h3 (by omega)]
  exact ⟨rfl,Nat.dvd_add (dvd_trans (by decide : 2^6 ∣ 2^20) h3) (dvd_mul_left _ _),by omega⟩
end QuadStep
