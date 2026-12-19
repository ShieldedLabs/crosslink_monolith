module

public import Terminal
public import Mathlib.Logic.Equiv.Fin.Basic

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

/-- Each committed lane supplies its low-point evaluation. This covers
the OOD claim over the whole stack and a wiring block starting at a lane
boundary. The omitted lanes in the final partial cube are zero. -/
theorem lane_values (q : Fin g → Fin (2^b) → K) (lo : Fin b → K) (hi : List K) :
    (∑ l, eqWeight hi l.val * value (q l) lo) =
    ∑ l, ∑ i, eqWeight (List.ofFn lo ++ hi) (l.val * 2^b + i.val) * q l i := by
  simp only [value, offset, Finset.mul_sum, mul_assoc]

/-- The same 32 words per lane give the terminal wiring message
before sampling word challenges and the opening after sampling them. -/
def wireRow (rows : Rows K g b) (r : Fin b → K) (i : Fin g) (j : Fin 32) : K :=
  value (fun k => rows i k j) r

theorem wire_message (rows : Rows K g b) (r : Fin b → K) (hi : List K) (j : Fin 32) :
    (∑ i, eqWeight hi i.val * wireRow rows r i j) = words rows r hi j :=
  lane_values (fun i k => rows i k j) r hi

theorem wire_opening (rows : Rows K g b) (r : Fin b → K) (w : Fin 5 → K) (i : Fin g) :
    value (wireRow rows r i) w = block rows w r i := by
  simp only [block, wireRow, value, Finset.mul_sum, Finset.sum_mul]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro k _
  apply Finset.sum_congr rfl
  intro j _
  ring

/-- For a single fixed bit in a 64-word strip, first fold calls down to
one row per lane, then words, then lanes. This is the direct evaluation
in little-endian word, call and lane order. -/
theorem lane_slice (q : Fin g → Fin (2^b) → Fin (2^6) → K)
    (w : Fin 6 → K) (r : Fin b → K) (hi : List K) :
    (∑ l, eqWeight hi l.val *
      value (fun j => value (fun i => q l i j) r) w) =
    ∑ l, ∑ i, ∑ j, eqWeight (List.ofFn w ++ (List.ofFn r ++ hi))
      ((l.val * 2^b + i.val) * 2^6 + j.val) * q l i j := by
  simp only [value, offset, Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro l _
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro j _
  ring

/-- Fix one additive coordinate of the extension field. Packing this
coordinate of each of the 64 slices gives its column of the projection
of the original words. The basis and coordinate map are parameters. -/
theorem lane_transpose {B : Type} [Field B] (coord : K →+ B) (basis : Fin 64 → B)
    (bits : Fin g → Fin 64 → Bool) (weight : Fin g → K) :
    (∑ i, basis i * coord (∑ j, if bits j i then weight j else 0)) =
    ∑ j, coord (weight j) * ∑ i, if bits j i then basis i else 0 := by
  simp only [map_sum, Finset.mul_sum]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro j _
  apply Finset.sum_congr rfl
  intro i _
  cases bits j i <;> simp [mul_comm]

/-- Storage order when filling the witness in parallel. Each combination
of strip, group, lane and word writes exactly one location, and every
location has one such source. -/
def stackIndex (tiles : ℕ) :
    (Fin 3 × Fin tiles × Fin 8 × Fin 64) ≃ Fin (3 * (tiles * (8 * 64))) :=
  (Equiv.prodCongr (Equiv.refl _) <|
    (Equiv.prodCongr (Equiv.refl _) finProdFinEquiv).trans finProdFinEquiv).trans finProdFinEquiv

theorem stack_position (tiles : ℕ) (s : Fin 3) (i : Fin tiles) (j : Fin 8) (w : Fin 64) :
    (stackIndex tiles (s, i, j, w)).val =
      ((s.val * tiles + i.val) * 8 + j.val) * 64 + w.val := by
  simp [stackIndex, finProdFinEquiv]
  ring

/-- The last group can repeat its last active input for computation.
Only active lanes reach the commitment. This includes zero active lanes. -/
theorem stack_padding {α : Type} [Zero α] (row : ℕ → α) (active i : ℕ) (lane : Fin 8) :
    let n := min (active - 8 * i) 8
    (if lane.val < n then row (8 * i + min lane.val (n - 1)) else 0) =
    if 8 * i + lane.val < active then row (8 * i + lane.val) else 0 := by
  dsimp only
  have h := lane.isLt
  split_ifs with h₁ h₂
  · congr 1
    omega
  · omega
  · omega
  · rfl

end FatPointer.PackedIO
