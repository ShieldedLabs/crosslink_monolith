/-!
# Index facts for `dense_rows` and the partial sums of `histograms` / `reduce_sums`

Only where threads read and write; the values (BitFold lookups, lane parities) are not
modelled here.
-/

namespace MetalSumcheck

theorem takeThen {α : Sort u} {c : Prop} [Decidable c] {a b : α} (h : c) : (if c then a else b) = a := by
  simp [h]

theorem takeElse {α : Sort u} {c : Prop} [Decidable c] {a b : α} (h : ¬c) : (if c then a else b) = b := by
  simp [h]

/-- `USED_BITS = 36 * 32 + 336 * 32`. -/
def usedBits : Nat := 36 * 32 + 336 * 32

/-- Element (three words) of the output that thread `t` writes for coordinate `c`, and,
when `last`, the extra element the `c == 0` thread writes at `USED_BITS`. `U` is
`USED_BITS`. -/
def denseElem (U t : Nat) (last : Bool) : Nat :=
  (t / U) * (U + 1) + (if last then U else t % U)

/-- A write happens: every thread writes its coordinate; only `c == 0` writes the last. -/
def DenseWrites (U rows t : Nat) (last : Bool) : Prop :=
  t < rows * U ∧ (last = true → t % U = 0)

variable {U : Nat}

theorem dense_lt (pos : 0 < U) {rows t : Nat} {last : Bool} (h : DenseWrites U rows t last) :
    denseElem U t last < rows * (U + 1) := by
  have r : t / U < rows := Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact h.1)
  have m : t % U < U := Nat.mod_lt t pos
  have := Nat.mul_le_mul_right (U + 1) (show t / U + 1 ≤ rows from r)
  rw [Nat.add_mul, Nat.one_mul] at this
  unfold denseElem
  cases last
  · rw [takeElse (by decide)]; omega
  · rw [takeThen rfl]; omega

theorem row_split {U a r a' r' : Nat} (hr : r < U + 1) (hr' : r' < U + 1)
    (eq : a * (U + 1) + r = a' * (U + 1) + r') : a = a' ∧ r = r' := by
  have dv (x y : Nat) (hy : y < U + 1) : (x * (U + 1) + y) / (U + 1) = x := by
    rw [Nat.mul_comm, Nat.mul_add_div (by omega), Nat.div_eq_of_lt hy, Nat.add_zero]
  have : a = a' := by rw [← dv a r hr, ← dv a' r' hr', eq]
  subst this
  exact ⟨rfl, by omega⟩

/-- No element is written twice. -/
theorem dense_inj (pos : 0 < U) {rows t t' : Nat} {last last' : Bool}
    (h : DenseWrites U rows t last) (h' : DenseWrites U rows t' last')
    (e : denseElem U t last = denseElem U t' last') : t = t' ∧ last = last' := by
  have m : t % U < U := Nat.mod_lt t pos
  have m' : t' % U < U := Nat.mod_lt t' pos
  have d := Nat.div_add_mod t U
  have d' := Nat.div_add_mod t' U
  have z := h.2
  have z' := h'.2
  unfold denseElem at e
  cases last <;> cases last'
  · rw [takeElse (by decide), takeElse (by decide)] at e
    obtain ⟨a, b⟩ := row_split (by omega) (by omega) e
    rw [a, b] at d
    exact ⟨by omega, rfl⟩
  · rw [takeElse (by decide), takeThen rfl] at e
    obtain ⟨_, b⟩ := row_split (by omega) (by omega) e
    omega
  · rw [takeThen rfl, takeElse (by decide)] at e
    obtain ⟨_, b⟩ := row_split (by omega) (by omega) e
    omega
  · rw [takeThen rfl, takeThen rfl] at e
    obtain ⟨a, _⟩ := row_split (by omega) (by omega) e
    have z0 := z rfl
    have z1 := z' rfl
    rw [a] at d
    exact ⟨by omega, rfl⟩

/-- Every element of every row is written. -/
theorem dense_surj (pos : 0 < U) {rows e : Nat} (h : e < rows * (U + 1)) :
    ∃ t last, DenseWrites U rows t last ∧ denseElem U t last = e := by
  have r : e / (U + 1) < rows := Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact h)
  have m : e % (U + 1) < U + 1 := Nat.mod_lt e (by omega)
  have d := Nat.div_add_mod e (U + 1)
  rw [Nat.mul_comm] at d
  have bound := Nat.mul_le_mul_right U (show e / (U + 1) + 1 ≤ rows from r)
  rw [Nat.add_mul, Nat.one_mul] at bound
  have dv (y : Nat) (hy : y < U) :
      (e / (U + 1) * U + y) / U = e / (U + 1) ∧ (e / (U + 1) * U + y) % U = y := by
    constructor
    · rw [Nat.mul_comm, Nat.mul_add_div pos, Nat.div_eq_of_lt hy, Nat.add_zero]
    · rw [Nat.mul_comm, Nat.mul_add_mod_self_left, Nat.mod_eq_of_lt hy]
  by_cases c : e % (U + 1) < U
  · refine ⟨e / (U + 1) * U + e % (U + 1), false, ⟨by omega, fun x => by cases x⟩, ?_⟩
    unfold denseElem
    rw [(dv _ c).1, (dv _ c).2, takeElse (by decide)]
    exact d
  · refine ⟨e / (U + 1) * U + 0, true, ⟨by omega, fun _ => (dv 0 pos).2⟩, ?_⟩
    unfold denseElem
    rw [(dv 0 pos).1, takeThen rfl]
    omega

/-- The two plane words a thread reads, `bits[(2r) * USED_BITS + c]` and the next plane's,
are inside the `2 * rows` planes the host allocates. -/
theorem dense_reads (pos : 0 < U) {rows t : Nat} (h : t < rows * U) :
    (2 * (t / U) + 1) * U + t % U < 2 * rows * U := by
  have r : t / U < rows := Nat.div_lt_of_lt_mul (by rw [Nat.mul_comm]; exact h)
  have m : t % U < U := Nat.mod_lt t pos
  have := Nat.mul_le_mul_right U (show 2 * (t / U) + 1 + 1 ≤ 2 * rows by omega)
  rw [Nat.add_mul (2 * (t / U) + 1), Nat.one_mul] at this
  omega

theorem used_bits_pos : 0 < usedBits := by decide

/-! ## Key bits of the first rounds -/

/-- `KEY_BITS = 4 * 64 + 8`. -/
def keyBits : Nat := 4 * 64 + 8

/-- The word count as fixed in 6d25581da and as it was before. -/
theorem per_lane : (keyBits + 31) / 32 = 9 ∧ keyBits / 32 = 8 := by decide

/-- With eight words the lanes hold key bits below 256 only: the four tail sums,
key bits 256..259, were never accumulated or stored. -/
theorem eight_words_miss_tail (k lane : Nat) (hk : k < 8) (hl : lane < 32) :
    32 * k + lane < 256 := by omega

/-- With nine words every one of the 260 sums the CPU reads has its lane and word, and
the store bound `32 * k + lane < KEY_BITS` keeps it. -/
theorem nine_words_cover (b : Nat) (hb : b < 260) :
    ∃ k lane, k < 9 ∧ lane < 32 ∧ b = 32 * k + lane ∧ 32 * k + lane < keyBits :=
  ⟨b / 32, b % 32, by omega, by omega, by omega, by unfold keyBits; omega⟩

/-- A stored partial sum word, limb `l` of key bit `32k + lane` of group `g` of a plane,
stays inside that group's `KEY_BITS * 6` words; `reduce_sums` reads only such words. -/
theorem partial_bounds (g k lane l i : Nat) (hg : g < 4) (hl : l < 6)
    (keep : 32 * k + lane < keyBits) (hi : i < 260 * 6) :
    (32 * k + lane) * 6 + l < keyBits * 6 ∧ g * (keyBits * 6) + i < 4 * keyBits * 6 := by
  unfold keyBits at *; omega

end MetalSumcheck
