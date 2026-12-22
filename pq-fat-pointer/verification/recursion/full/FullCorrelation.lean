module
public import Wiring

/-!
Coefficient model of the signer transpose in engine/src/flat/full/factors.rs.
All coordinates are natural numbers. The port vector has n entries. The low
table has width 2^p.length. Only the boundary correction needs characteristic two.
-/
@[expose] public section
namespace Compact.Correlation
open FatPointer.Wiring

variable {F : Type} [CommSemiring F]

/-- Coefficients of the equality polynomial translated by z positions. -/
def lane (p : List F) (z k : ℕ) : F :=
  if z ≤ k ∧ k < z + 2 ^ p.length then eqWeight p (k-z) else 0

/-- Sparse multiplication by 1 + r + r X^s. -/
def update (s : ℕ) (r : F) (a : ℕ → F) (k : ℕ) : F :=
  a k + r * (a k + if s ≤ k then a (k-s) else 0)

theorem lane_step (p : List F) (z k : ℕ) (r : F) :
    lane (p ++ [r]) z k = update (2 ^ p.length) r (lane p z) k := by
  simp only [lane, update, List.length_append, List.length_singleton, pow_succ,
    eqWeight_append]
  have pos := Nat.two_pow_pos p.length
  by_cases lo : z ≤ k
  · by_cases mid : k < z + 2 ^ p.length
    · rw [ite_eq_left ⟨lo, by omega⟩, ite_eq_left ⟨lo,mid⟩,
        Nat.div_eq_of_lt (show k-z < 2 ^ p.length by omega),
        Nat.mod_eq_of_lt (show k-z < 2 ^ p.length by omega)]
      split <;> simp [eqWeight]
      all_goals first | ring1 | (split <;> first | omega | ring)
    · by_cases hi : k < z + 2 ^ p.length * 2
      · have hd : (k-z) / 2 ^ p.length = 1 :=
          Nat.div_eq_of_lt_le (by omega) (by omega)
        rw [ite_eq_left ⟨lo, hi⟩, ite_eq_right (by omega), ite_eq_left (by omega),
          ite_eq_left ⟨by omega,by omega⟩, hd, Nat.mod_eq_sub_mod (by omega),
          Nat.mod_eq_of_lt (by omega), show k-z-2^p.length = k-2^p.length-z by omega]
        simp [eqWeight]
      · split_ifs <;> first | omega | simp
  · split_ifs <;> first | omega | simp

def coeff (p : List F) (n : ℕ) (w : ℕ → F) (k : ℕ) : F :=
  ∑ j ∈ Finset.range n, lane p (n-1-j) k * w j

theorem coeff_step (p : List F) (n : ℕ) (w : ℕ → F) (k : ℕ) (r : F) :
    coeff (p ++ [r]) n w k = update (2 ^ p.length) r (coeff p n w) k := by
  unfold coeff
  simp only [lane_step, update]
  by_cases h : 2 ^ p.length ≤ k <;>
    simp only [h, ite_true, ite_false, add_mul, mul_add, mul_assoc,
      Finset.sum_add_distrib, Finset.mul_sum, add_zero]

theorem initial (n : ℕ) (w : ℕ → F) (k : ℕ) :
    coeff [] n w k = if k < n then w (n-1-k) else 0 := by
  unfold coeff
  by_cases hk : k < n
  · rw [ite_eq_left hk, Finset.sum_eq_single (n-1-k)]
    · simp [lane, eqWeight, show n-1-(n-1-k) = k by omega]
    · intro j hj ne
      rw [Finset.mem_range] at hj
      simp only [lane, List.length_nil, pow_zero, ite_eq_right (show ¬(n-1-j ≤ k ∧ k < n-1-j+1) by omega), zero_mul]
    · simp [Finset.mem_range, show n-1-k < n by omega]
  · rw [ite_eq_right hk]
    apply Finset.sum_eq_zero
    intro j hj
    rw [Finset.mem_range] at hj
    simp only [lane, List.length_nil, pow_zero, ite_eq_right (show ¬(n-1-j ≤ k ∧ k < n-1-j+1) by omega), zero_mul]

/-- The predecessor block sends low coordinate zero to a distinct source.
The extra summand is the reversed port array multiplied by the first weight. -/
def corrected (p : List F) (n : ℕ) (w : ℕ → F) (edge : Bool) (k : ℕ) : F :=
  coeff p n w k + if edge then eqWeight p 0 * coeff [] n w k else 0

def term (p : List F) (n : ℕ) (w : ℕ → F) (edge : Bool) (k j : ℕ) : F :=
  if edge = true ∧ k = n-1-j then 0 else lane p (n-1-j) k * w j

theorem remove_first (two : ∀ x : F, x + x = 0)
    (p : List F) (n : ℕ) (w : ℕ → F) (edge : Bool) (k : ℕ) :
    corrected p n w edge k = ∑ j ∈ Finset.range n, term p n w edge k j := by
  cases edge
  · simp [corrected, term, coeff]
  · simp only [corrected, coeff, ite_true, Finset.mul_sum, ← Finset.sum_add_distrib]
    apply Finset.sum_congr rfl
    intro j _
    by_cases h : k = n-1-j
    · rw [h]
      simp [term, lane, eqWeight, two]
    · have h0 : lane ([] : List F) (n-1-j) k = 0 := by
        simp only [lane, List.length_nil, pow_zero, ite_eq_right (show ¬(n-1-j ≤ k ∧ k < n-1-j+1) by omega)]
      simp [term, h, h0]

/-- Ordinary slices start at a port boundary, low zero, or just after a
separately forwarded predecessor. Each ends at the first exhausted array. -/
structure Slice (width n start low len : ℕ) (edge : Bool) : Prop where
  live : start < n
  valid : low < width
  begins : start = 0 ∨ low = 0 ∨ (edge = true ∧ low = 1)
  ordinary : edge = true → low ≠ 0
  length : len = min (width-low) (n-start)

private theorem interval (f : ℕ → F) {n start len : ℕ}
    (fits : start + len ≤ n)
    (outside : ∀ j, j < n → (j < start ∨ start+len ≤ j) → f j = 0) :
    ∑ j ∈ Finset.range n, f j = ∑ j ∈ Finset.range len, f (start+j) := by
  have e : n = start + len + (n-(start+len)) := by omega
  conv => lhs; rw [e, Finset.sum_range_add, Finset.sum_range_add]
  have a : ∑ j ∈ Finset.range start, f j = 0 := by
    apply Finset.sum_eq_zero
    intro j hj
    rw [Finset.mem_range] at hj
    exact outside j (by omega) (by omega)
  have b : ∑ j ∈ Finset.range (n-(start+len)), f (start+len+j) = 0 := by
    apply Finset.sum_eq_zero
    intro j hj
    rw [Finset.mem_range] at hj
    exact outside _ (by omega) (by omega)
  rw [a, b, zero_add, add_zero]

def direct (p : List F) (w : ℕ → F) (start low len : ℕ) : F :=
  ∑ j ∈ Finset.range len, eqWeight p (low+j) * w (start+j)

/-- An ordinary slice, including a wrapped suffix, is exactly one coefficient.
The final lookup position fits the allocated vector even at either extreme. -/
theorem lookup (two : ∀ x : F, x + x = 0) (p : List F) (w : ℕ → F)
    {n start low len : ℕ} {edge : Bool}
    (h : Slice (2 ^ p.length) n start low len edge) :
    n-1+low-start < n + 2^p.length - 1 ∧
    corrected p n w edge (n-1+low-start) = direct p w start low len := by
  obtain ⟨hs,hl,hb,ho,he⟩ := h
  refine ⟨by omega, ?_⟩
  rw [remove_first two]
  unfold direct
  rw [interval _ (start := start) (len := len) (by omega)]
  · apply Finset.sum_congr rfl
    intro j hj
    rw [Finset.mem_range] at hj
    have ne : ¬(edge = true ∧ n-1+low-start = n-1-(start+j)) := by
      rintro ⟨e,eq⟩
      exact ho e (by omega)
    rw [term, ite_eq_right ne, lane, ite_eq_left ⟨by omega,by omega⟩,
      show n-1+low-start-(n-1-(start+j)) = low+j by omega]
  · intro j hj other
    rw [term, lane]
    split
    · rfl
    · rename_i notEdge
      have outside : ¬(n-1-j ≤ n-1+low-start ∧ n-1+low-start < n-1-j+2^p.length) := by
        intro inside
        rcases hb with h | h | ⟨hedge,h⟩
        · omega
        · omega
        · exact notEdge ⟨hedge,by omega⟩
      rw [ite_eq_right outside, zero_mul]

/-- The exceptional slice contains exactly the separately routed first term. -/
theorem predecessor (p : List F) (w : ℕ → F) (start : ℕ) :
    eqWeight p 0 * w start = direct p w start 0 1 := by
  simp [direct]

/-- The next cursor is live only if this slice reached the next tile or
consumed the single predecessor entry. -/
theorem next_slice {width n row start : ℕ} {edge : Bool}
    (hw : 0 < width) (live : start < n) :
    let low := (row*n+start) % width
    let len := if edge = true ∧ low = 0 then 1 else min (width-low) (n-start)
    0 < len ∧ start+len ≤ n ∧
      (start+len < n → (row*n+(start+len)) % width = 0 ∨
        (edge = true ∧ (row*n+(start+len)) % width = 1)) := by
  dsimp only
  have hl := Nat.mod_lt (row*n+start) hw
  split
  · rename_i h
    refine ⟨by omega, by omega, fun _ => ?_⟩
    rw [← Nat.add_assoc, ← Nat.mod_add_mod, h.2, Nat.zero_add]
    by_cases hw1 : width = 1
    · simp [hw1]
    · exact Or.inr ⟨h.1, Nat.mod_eq_of_lt (by omega)⟩
  · refine ⟨by omega, by omega, fun next => Or.inl ?_⟩
    rw [← Nat.add_assoc, ← Nat.mod_add_mod]
    rw [show (row*n+start)%width + min (width-(row*n+start)%width) (n-start) = width by omega,
      Nat.mod_self]

/-- During the descending pass all coefficients starting at cut have been
updated. Lower ones, including the source at k-step, retain their old value. -/
def frontier (old new : ℕ → F) (cut j : ℕ) : F :=
  if cut ≤ j then new j else old j

theorem descend (p : List F) (n : ℕ) (w : ℕ → F) (r : F) {k : ℕ}
    (live : 2 ^ p.length ≤ k) :
    let state := frontier (coeff p n w) (coeff (p ++ [r]) n w) (k+1)
    let v := state k + r * (state k + state (k-2^p.length))
    (fun j => if j = k then v else state j) =
      frontier (coeff p n w) (coeff (p ++ [r]) n w) k := by
  dsimp only
  funext j
  by_cases h : j = k
  · subst j
    have pos := Nat.two_pow_pos p.length
    rw [ite_eq_left rfl, frontier, ite_eq_right (by omega), frontier, ite_eq_right (by omega),
      frontier, ite_eq_left le_rfl, coeff_step, update, ite_eq_left live]
  · rw [ite_eq_right h, frontier, frontier]
    split_ifs <;> first | rfl | omega

theorem prefix_update (p : List F) (n : ℕ) (w : ℕ → F) (r : F) {k : ℕ}
    (hk : k < 2 ^ p.length) :
    coeff (p ++ [r]) n w k = coeff p n w k + r * coeff p n w k := by
  rw [coeff_step, update, ite_eq_right (by omega), add_zero]

theorem tail_zero (p : List F) {n k : ℕ} (w : ℕ → F)
    (hk : n+2^p.length-1 ≤ k) : coeff p n w k = 0 := by
  apply Finset.sum_eq_zero
  intro j hj
  rw [Finset.mem_range] at hj
  rw [lane, ite_eq_right (by omega), zero_mul]

/-- High coordinates can be folded into the mix before forwarding either
the low table or a whole dot product. No division is required. -/
theorem scale (p q : List F) (w : ℕ → F) (block start low len : ℕ)
    (fits : low + len ≤ 2^p.length) (mix beta signer : F) :
    (mix * eqWeight q block) * beta * signer * direct p w start low len =
    mix * beta * signer * ∑ j ∈ Finset.range len,
      eqWeight (p ++ q) (block * 2^p.length + (low+j)) * w (start+j) := by
  unfold direct
  rw [Finset.mul_sum, Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro j hj
  rw [Finset.mem_range] at hj
  have h : low+j < 2^p.length := by omega
  rw [eqWeight_append, Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt h,
    Nat.add_comm (block * _), Nat.add_mul_div_right _ _ (Nat.two_pow_pos p.length),
    Nat.div_eq_of_lt h, Nat.zero_add]
  ring

end Compact.Correlation
