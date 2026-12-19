module

public import Terminal

@[expose] public section

/-! Block decomposition in engine/src/flat/packing.rs. The first strip
holds words 0..31 of every row queried by links.rs. Unused cells of the
final block are zero. Both statements use the same active block count. -/
namespace FatPointer.PackedIO
open Wiring Terminal

variable {K : Type} [Field K] {g b : ℕ}

abbrev Rows (K : Type) (g b : ℕ) := Fin g → Fin (2^b) → Fin 32 → K

def block (rows : Rows K g b) (w : Fin 5 → K) (r : Fin b → K) (i : Fin g) : K :=
  ∑ j, value (rows i j) w * eqWeight (List.ofFn r) j.val

def words (rows : Rows K g b) (r : Fin b → K) (hi : List K) (l : Fin 32) : K :=
  ∑ i, ∑ j, eqWeight (List.ofFn r ++ hi) (i.val * 2^b + j.val) * rows i j l

theorem offset (r : Fin b → K) (hi : List K) (i : ℕ) (j : Fin (2^b)) :
    eqWeight (List.ofFn r ++ hi) (i * 2^b + j.val) =
    eqWeight hi i * eqWeight (List.ofFn r) j.val := by
  rw [eqWeight_append, List.length_ofFn, Nat.add_comm, Nat.mul_comm i,
    Nat.add_mul_div_left _ _ (Nat.two_pow_pos b), Nat.div_eq_of_lt j.isLt, Nat.zero_add,
    Nat.add_mul_mod_self_left, Nat.mod_eq_of_lt j.isLt]

/-- Combining actual block openings recovers the evaluation of the 32
word vector on the full row cube, including a non-power-of-two block count. -/
theorem combine (rows : Rows K g b) (w : Fin 5 → K) (r : Fin b → K) (hi : List K) :
    (∑ i, block rows w r i * eqWeight hi i.val) = value (words rows r hi) w := by
  simp only [block,value,words,offset,Finset.sum_mul,Finset.mul_sum]
  conv_rhs => rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  conv_rhs => rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro j _
  apply Finset.sum_congr rfl
  intro l _
  ring

theorem verify_iff (rows : Rows K g b) (w : Fin 5 → K) (r : Fin b → K) (hi : List K)
    (openings : Fin g → K) (exactOpen : ∀ i, openings i = block rows w r i)
    (sent : Fin 32 → K) :
    (∑ i, openings i * eqWeight hi i.val) = value sent w ↔
      value (words rows r hi) w = value sent w := by
  rw [funext exactOpen, combine]

end FatPointer.PackedIO
