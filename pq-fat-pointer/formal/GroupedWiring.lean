module

public import WireGuard

@[expose] public section

/-! The prover folds nine pairs of weights and values. The verifier
still evaluates all 18 wiring columns. We prove equality for arbitrary
linear combinations of rows, including both messages of each round. -/
namespace FatPointer.GroupedWiring
open Wiring WireGuard
variable {F : Type} {n : ℕ}

def seen (xs : List (Wire F n)) (i : Fin n) : BitVec 32 :=
  ((xs.map slot).foldl mark empty).seen i

private theorem final_clear (s : Destinations n) (slots : List (Slot n)) (p : Slot n) :
    clear (slots.foldl mark s) p ↔ clear s p ∧ p ∉ slots := by
  induction slots generalizing s with
  | nil => simp
  | cons q qs ih =>
    simp only [List.foldl_cons, ih, clear_mark, List.mem_cons, ne_eq]
    tauto

theorem seen_iff (xs : List (Wire F n)) (i : Fin n) (j : Col) :
    (seen xs i).getLsbD j.val = true ↔ ∃ w ∈ xs, w.row = i ∧ w.col = j := by
  let p : Slot n := (i, ⟨j.val, by omega⟩)
  have h : (seen xs i).getLsbD j.val = false ↔ p ∉ xs.map slot := by
    change clear ((xs.map slot).foldl mark empty) p ↔ _
    rw [final_clear]
    simp [clear, empty]
  rw [← Bool.not_eq_false, h, not_not]
  simp [List.mem_map, p, slot, Prod.ext_iff, Fin.ext_iff]

variable [CommSemiring F]

/-- Aggregate the coefficients of repeated key words before multiplying.
Only rows with the matching key belong to this set. A different initial
key and a copied salt remain ordinary single-row constraints. -/
theorem shared_key (rows : Finset (Fin n)) (r e : Fin n → F) (key column : F) :
    ((∑ i ∈ rows, r i) * key) * column = ∑ i ∈ rows, r i * column * key ∧
    (∑ i ∈ rows, r i * e i) * column = ∑ i ∈ rows, r i * column * e i := by
  simp only [Finset.sum_mul, mul_right_comm _ key column, mul_right_comm _ (e _) column, and_self]

/-- Source contributions can only reach output columns. An input
destination contributes exactly once if its guard bit is set. -/
theorem input_weight (r : Fin n → F) (c : Col → F) (xs : List (Wire F n))
    (unique : Distinct xs) (i : Fin n) (j : Col) (hj : j.val < 14) :
    (dense r c xs).matrix i j = if (seen xs i).getLsbD j.val then r i * c j else 0 := by
  induction xs with
  | nil => simp [dense, seen, empty]
  | cons w xs ih =>
    obtain ⟨free, tail⟩ := List.pairwise_cons.mp unique
    have step : (dense r c (w :: xs)).matrix i j =
        (if w.row = i ∧ w.col = j then r i * c j else 0) + (dense r c xs).matrix i j := by
      have outside (k : Lane) : j ≠ output k := by
        intro h
        rw [h, output] at hj
        simp at hj
      have atCol (a : Fin n) (b : Col) : hit i a * (hit j b * (r a * c b)) =
          if a = i ∧ b = j then r i * c j else 0 := by
        by_cases hi : a = i
        · by_cases he : b = j
          · simp [hi, he, hit]
          · simp [hit, he, Ne.symm he]
        · simp [hit, hi, Ne.symm hi]
      have skip (k : Lane) : hit j (output k) = (0 : F) := by simp [hit, outside]
      cases w <;> simp only [dense, Wire.row, Wire.col, atCol, skip, zero_mul, mul_zero, add_zero] <;> rfl
    rw [step, ih tail]
    by_cases hw : w.row = i ∧ w.col = j
    · have yes := (seen_iff (w :: xs) i j).mpr ⟨w, List.mem_cons_self, hw⟩
      have no : ¬ (seen xs i).getLsbD j.val = true := by
        rw [seen_iff]
        rintro ⟨v, hv, h, k⟩
        rcases free v hv with h' | h'
        · exact h' (hw.1.trans h.symm)
        · exact h' (hw.2.trans k.symm)
      simp [yes, hw, no]
    · have eq : (seen (w :: xs) i).getLsbD j.val = true ↔
          (seen xs i).getLsbD j.val = true := by
        rw [seen_iff, seen_iff]
        simp [hw]
      simp [hw, eq]

abbrev Bin := Fin 9

def bin (j : Col) : Bin :=
  if h : j.val ≥ 14 then ⟨j.val - 9, by omega⟩
  else if h : 4 ≤ j.val ∧ j.val < 12 then ⟨j.val / 2 - 1, by omega⟩
  else 0

def validMask (s : BitVec 32) : Prop :=
  s &&& 0x300f#32 = 0x300f#32 ∧ (s ^^^ (s >>> 1)) &&& 0x550#32 = 0#32

def selected (s : BitVec 32) (g : Bin) : Bool :=
  g == 0 || s.getLsbD (2 * g.val + 2)

/-- The Rust masks require columns 0–3, 12 and 13. Each of the other
four pairs must have equal bits, including when both are absent. -/
theorem mask_eq (s : BitVec 32) (valid : validMask s) (j : Col) (hj : j.val < 14) :
    selected s (bin j) = s.getLsbD j.val := by
  have columns : ∀ j : Col, j.val < 14 →
      (bin j = 0 ∧ (0x300f#32).getLsbD j.val = true) ∨
      (bin j ≠ 0 ∧ ((2 * (bin j).val + 2 = j.val) ∨
        ((0x550#32).getLsbD (2 * (bin j).val + 2) = true ∧
         1 + (2 * (bin j).val + 2) = j.val))) := by decide
  rcases columns j hj with ⟨h, e⟩ | ⟨h, e | ⟨m, e⟩⟩
  · have eq := congrArg (fun w : BitVec 32 => w.getLsbD j.val) valid.1
    simp [e] at eq
    simp [selected, h, eq]
  · simp [selected, h, e]
  · have eq := congrArg (fun w : BitVec 32 => w.getLsbD (2 * (bin j).val + 2)) valid.2
    simp only [BitVec.getLsbD_and, BitVec.getLsbD_xor, BitVec.getLsbD_ushiftRight,
      m, e, Bool.and_true, BitVec.getLsbD_zero] at eq
    simpa [selected, show (bin j == 0) = false from beq_eq_false_iff_ne.mpr h] using eq

/-- The last four groups keep the full source and fixed-output
coefficients. Their multiplier on the value side is one. -/
def coefficient (c : Col → F) (j : Col) : F := if j.val < 14 then c j else 1

def weight (r : Fin n → F) (c : Col → F) (xs : List (Wire F n)) (i : Fin n) (g : Bin) : F :=
  if g.val < 5 then
    if selected (seen xs i) g then r i else 0
  else (dense r c xs).matrix i ⟨g.val + 9, by omega⟩

theorem factor (r : Fin n → F) (c : Col → F) (xs : List (Wire F n))
    (unique : accepts xs) (valid : ∀ i, validMask (seen xs i)) (i : Fin n) (j : Col) :
    (dense r c xs).matrix i j = weight r c xs i (bin j) * coefficient c j := by
  by_cases hj : j.val < 14
  · have small : (bin j).val < 5 := by unfold bin; split_ifs <;> simp <;> omega
    rw [input_weight r c xs ((accepts_iff_distinct xs).mp unique) i j hj]
    simp [weight, small, mask_eq _ (valid i) j hj, coefficient, hj, ite_mul]
  · have large : 5 ≤ (bin j).val := by simp [bin, Nat.le_of_not_gt hj]; omega
    have col : (⟨(bin j).val + 9, by omega⟩ : Col) = j := by
      ext
      simp [bin, Nat.le_of_not_gt hj]
      omega
    simp [coefficient, hj, weight, Nat.not_lt.mpr large, col]

def grouped (c x : Col → F) (g : Bin) : F :=
  ∑ j, if bin j = g then coefficient c j * x j else 0

/-- The two sides can be folded with arbitrary weights. A lower
half, a difference of two halves, and every interpolation after
sampling a challenge are all special cases. A missing row contributes
zero to each side. Values in unmarked columns are still included. -/
theorem folded_product (r : Fin n → F) (c : Col → F) (xs : List (Wire F n))
    (unique : accepts xs) (valid : ∀ i, validMask (seen xs i))
    (x : Fin n → Col → F) (a b : Fin n → F) :
    (∑ g, (∑ i, a i * weight r c xs i g) * (∑ k, b k * grouped c (x k) g)) =
      dot (project (dense r c xs) a) (fun j => ∑ k, b k * x k j) := by
  let w (g : Bin) := ∑ i, a i * weight r c xs i g
  have left (j : Col) : project (dense r c xs) a j = w (bin j) * coefficient c j := by
    simp only [project, w, Finset.sum_mul, factor r c xs unique valid, mul_assoc]
  have right (g : Bin) : (∑ k, b k * grouped c (x k) g) =
      grouped c (fun j => ∑ k, b k * x k j) g := by
    simp only [grouped, Finset.mul_sum]
    rw [Finset.sum_comm]
    apply Finset.sum_congr rfl
    intro j _
    by_cases h : bin j = g
    · simp only [h, ite_true, mul_left_comm (b _) (coefficient c j)]
    · simp [h]
  have combine (y : Col → F) : (∑ g, w g * grouped c y g) =
      dot (project (dense r c xs) a) y := by
    simp only [grouped, dot, left, Finset.mul_sum, mul_ite, mul_zero]
    rw [Finset.sum_comm]
    simp [mul_assoc]
  simp only [right]
  exact combine _

/-- Split the first quadratic message into paired and unpaired positions.
An index can include both the row and its column group. The single sum
over the unpaired positions can be computed when the rows are written. -/
theorem split_first_round {ι : Type} [DecidableEq ι] (paired tail : Finset ι)
    (disjoint : Disjoint paired tail) (a b x y : ι → F)
    (padding : ∀ i ∈ tail, b i = 0 ∧ y i = 0) :
    (∑ i ∈ paired ∪ tail, a i * x i,
     ∑ i ∈ paired ∪ tail, (a i + b i) * (x i + y i)) =
    ((∑ i ∈ paired, a i * x i) + ∑ i ∈ tail, a i * x i,
     (∑ i ∈ paired, (a i + b i) * (x i + y i)) + ∑ i ∈ tail, a i * x i) := by
  have same : (∑ i ∈ tail, (a i + b i) * (x i + y i)) = ∑ i ∈ tail, a i * x i := by
    apply Finset.sum_congr rfl
    intro i hi
    rw [(padding i hi).1, (padding i hi).2, add_zero, add_zero]
  rw [Finset.sum_union disjoint, Finset.sum_union disjoint, same]

end FatPointer.GroupedWiring
