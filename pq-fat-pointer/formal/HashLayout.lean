module

public import HashPacking
public import PackedIO

@[expose] public section

/-! The virtual witness has 256 words per call. Its first 186 words
    hold the trace. The committed stack contains three strips of 64
    words and omits whole groups of padding calls. -/
namespace FatPointer.HashRounds.Layout
open Wiring Packing
variable {K : Type} [Field K] {b k d g h : ℕ}

theorem prefix_sum {m n : ℕ} (le : m ≤ n) (f : Fin n → K)
    (zero : ∀ i, m ≤ i.val → f i = 0) :
    (∑ i, f i) = ∑ i : Fin m, f (Fin.castLE le i) := by
  symm
  apply Fintype.sum_of_injective (Fin.castLE le) (Fin.castLE_injective le)
  · intro i hi
    apply zero
    exact le_of_not_gt fun h => hi ⟨⟨i.val, h⟩, rfl⟩
  · intro i
    rfl

/-- The row index is a low call index followed by a group index. -/
def index (b k : ℕ) : (Fin (2^k) × Fin (2^b)) ≃ Fin (2^(b+k)) :=
  finProdFinEquiv.trans (finCongr (by rw [pow_add, mul_comm]))

theorem index_val (i : Fin (2^k)) (j : Fin (2^b)) :
    (index b k (i, j)).val = i.val * 2^b + j.val := by
  simp [index, finProdFinEquiv, Nat.add_comm, Nat.mul_comm]

theorem split_mass (a : Column K (b+k)) (lo : Fin b → K) (hi : Fin k → K) :
    mass (List.ofFn (Fin.append lo hi)) a =
    ∑ i : Fin (2^k), eqWeight (List.ofFn hi) i.val *
      ∑ j : Fin (2^b), eqWeight (List.ofFn lo) j.val * a (index b k (i, j)) := by
  rw [mass, ← Equiv.sum_comp (index b k), Fintype.sum_prod_type, List.ofFn_fin_append]
  simp only [index_val, PackedIO.offset, mul_assoc, Finset.mul_sum]

theorem padded_ge (a : BitIndex → K) (i : Fin (2^8)) (j : Fin 64) (hi : 186 ≤ i.val) :
    Layer.padded a i j = 0 := by
  unfold Layer.padded
  let z : Fin 4480 := ⟨i.val * 64 + j.val - 11904, by omega⟩
  have hz : finProdFinEquiv (i, j) = Fin.natAdd 11904 z := by
    ext
    simp [finProdFinEquiv, z]
    omega
  rw [hz, Fin.append_right]

theorem padded_fold (a : Fin (2^d) → BitIndex → K) (t : Fin d → K)
    (i : Fin (2^8)) (j : Fin 64) :
    Layer.padded (foldBits a t) i j =
      mass (List.ofFn t) (d := d) (fun c => Layer.padded (a c) i j) := by
  by_cases hi : 186 ≤ i.val
  · simp only [padded_ge _ i j hi, mass, mul_zero, Finset.sum_const_zero]
  let z : BitIndex := ⟨i.val * 64 + j.val, by omega⟩
  have hz : finProdFinEquiv (i, j) = Fin.castAdd 4480 z := by
    ext
    simp [finProdFinEquiv, z, Nat.add_comm, Nat.mul_comm]
  simp only [Layer.padded, hz, Fin.append_left, foldBits]

def place (f : Fin 3 → Fin g → K) (i : Fin (2^h)) :=
  if hi : i.val < 3*g then
    let p := finProdFinEquiv.symm (⟨i.val, hi⟩ : Fin (3*g))
    f p.1 p.2
  else 0

theorem place_sum (cap : 3*g ≤ 2^h) (f : Fin 3 → Fin g → K) :
    (∑ i, place (h := h) f i) = ∑ s, ∑ l, f s l := by
  rw [prefix_sum cap _ (fun i hi => by simp [place, Nat.not_lt.mpr hi]),
    ← Equiv.sum_comp (finProdFinEquiv (m := 3) (n := g)), Fintype.sum_prod_type]
  simp only [place, Fin.val_castLE, Fin.isLt, dite_true, Fin.eta, Equiv.symm_apply_apply]

theorem place_mul (f l : Fin 3 → Fin g → K) (i : Fin (2^h)) :
    place f i * place l i = place (fun s j => f s j * l s j) i := by
  unfold place
  split <;> simp

theorem padded_zero (i : Fin (2^8)) (j : Fin 64) :
    Layer.padded (0 : BitIndex → K) i j = 0 := by
  have hz : Fin.append (0 : BitIndex → K) (fun _ : Fin 4480 => (0 : K)) = 0 := by
    funext p
    refine Fin.addCases ?_ ?_ p <;> intro x <;> simp
  rw [Layer.padded, hz]
  rfl

abbrev Rows (K : Type) (b k : ℕ) := Fin (2^(b+k)) → BitIndex → K

def coeff (g h : ℕ) (strip : Fin 2 → K) (hi : Fin k → K) : Column K h :=
  place (g := g) (fun s l => eqWeight (List.ofFn hi) l.val * eqWeight (List.ofFn strip) s.val)

/-- Fix the strip and group. Fold the low call coordinates and
    the six word coordinates, leaving one field value per bit. -/
def block (a : Rows K b k) (words : Fin 6 → K) (lo : Fin b → K)
    (s : Fin (2^2)) (l : Fin (2^k)) (j : Fin 64) :=
  ∑ i : Fin (2^6), eqWeight (List.ofFn words) i.val *
    ∑ c : Fin (2^b), eqWeight (List.ofFn lo) c.val *
      Layer.padded (a (index b k (l, c))) (index 6 2 (s, i)) j

def blocks (hg : g ≤ 2^k) (h : ℕ) (a : Rows K b k)
    (words : Fin 6 → K) (lo : Fin b → K) : Blocks K h :=
  fun i j => place (g := g) (fun s l =>
    block a words lo (Fin.castLE (by decide : 3 ≤ 2^2) s) (Fin.castLE hg l) j) i

theorem strip_zero (a : Rows K b k) (words : Fin 6 → K) (lo : Fin b → K)
    (s : Fin (2^2)) (l : Fin (2^k)) (j : Fin 64) (hs : 3 ≤ s.val) :
    block a words lo s l j = 0 := by
  have high (i : Fin (2^6)) : 186 ≤ (index 6 2 (s,i)).val := by
    rw [index_val]
    omega
  simp only [block, padded_ge _ _ _ (high _), mul_zero, Finset.sum_const_zero]

theorem group_zero (a : Rows K b k) (words : Fin 6 → K) (lo : Fin b → K)
    (s : Fin (2^2)) (l : Fin (2^k)) (j : Fin 64) (hl : g ≤ l.val)
    (pad : ∀ i, g * 2^b ≤ i.val → a i = 0) :
    block a words lo s l j = 0 := by
  have high (c : Fin (2^b)) : g * 2^b ≤ (index b k (l,c)).val := by
    rw [index_val]
    exact Nat.le_trans (Nat.mul_le_mul_right _ hl) (Nat.le_add_right _ _)
  simp only [block, pad _ (high _), padded_zero, mul_zero, Finset.sum_const_zero]

theorem all_blocks (a : Rows K b k) (words : Fin 6 → K) (lo : Fin b → K)
    (strip : Fin 2 → K) (hi : Fin k → K) (j : Fin 64) :
    Layer.slices (foldBits a (Fin.append lo hi)) (Fin.append words strip) j =
      ∑ s, ∑ l, (eqWeight (List.ofFn hi) l.val * eqWeight (List.ofFn strip) s.val) *
        block a words lo s l j := by
  rw [Layer.slices, split_mass (b := 6) (k := 2)]
  simp only [padded_fold, split_mass (b := b) (k := k), block, Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro s _
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro l _
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro c _
  ring

/-- Combining the three stored strips and only the real groups gives
    the virtual 64 slices expected by the compression reduction. -/
theorem slices (hg : g ≤ 2^k) (cap : 3*g ≤ 2^h) (a : Rows K b k)
    (pad : ∀ i, g * 2^b ≤ i.val → a i = 0)
    (words : Fin 6 → K) (lo : Fin b → K) (strip : Fin 2 → K) (hi : Fin k → K) :
    virtual (coeff g h strip hi) (blocks hg h a words lo) =
      Layer.slices (foldBits a (Fin.append lo hi)) (Fin.append words strip) := by
  funext j
  rw [all_blocks, prefix_sum (by decide : 3 ≤ 2^2) _ (fun s hs => by
    simp only [strip_zero _ _ _ _ _ _ hs, mul_zero, Finset.sum_const_zero])]
  simp only [virtual, coeff, blocks, place_mul, place_sum cap]
  apply Finset.sum_congr rfl
  intro s _
  rw [prefix_sum hg _ (fun l hl => by rw [group_zero _ _ _ _ _ _ hl pad, mul_zero])]
  rfl

/-- At physical index ((i * 2^b + c) * 64 + w) the word is selected by
    strip and group, then by call within that group and word within the
    strip. `place` sets every unused high index to zero. -/
def cell (hg : g ≤ 2^k) (a : Rows K b k) (i : Fin (2^h))
    (c : Fin (2^b)) (w : Fin (2^6)) (j : Fin 64) : K :=
  place (g := g) (fun s l =>
    Layer.padded (a (index b k (Fin.castLE hg l, c)))
      (index 6 2 (Fin.castLE (by decide : 3 ≤ 2^2) s, w)) j) i

theorem low_slice (hg : g ≤ 2^k) (a : Rows K b k) (words : Fin 6 → K)
    (lo : Fin b → K) (i : Fin (2^h)) (j : Fin 64) :
    blocks hg h a words lo i j =
      Terminal.value (fun w => Terminal.value (fun c => cell hg a i c w j) lo) words := by
  by_cases hi : i.val < 3*g
  · simp only [blocks, place, hi, dite_true, block, Terminal.value, cell]
  · simp only [blocks, place, hi, dite_false, Terminal.value, cell, mul_zero, Finset.sum_const_zero]

theorem physical_slice (hg : g ≤ 2^k) (a : Rows K b k) (words : Fin 6 → K)
    (lo : Fin b → K) (t : Fin h → K) (j : Fin 64) :
    physical (blocks hg h a words lo) t j =
      ∑ i : Fin (2^h), ∑ c : Fin (2^b), ∑ w : Fin (2^6),
        eqWeight (List.ofFn words ++ (List.ofFn lo ++ List.ofFn t))
          ((i.val * 2^b + c.val) * 2^6 + w.val) * cell hg a i c w j := by
  simp only [physical, mass, low_slice]
  exact PackedIO.lane_slice (fun i c w => cell hg a i c w j) words lo (List.ofFn t)

end FatPointer.HashRounds.Layout
