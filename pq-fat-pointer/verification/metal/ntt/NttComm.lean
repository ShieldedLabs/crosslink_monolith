import NttField

/-!
# The shift-and-add product is symmetric

The kernel sums `t * x^j` over the bits of the operand `v`; `reference::mul(v, t)` in
ntt.rs sums `v * x^j` over the bits of `t`. Both are `mulBits` with the arguments in the
other order, and this file proves they are equal, so `tableMul_eq` speaks of the very
function the Rust reference calls.
-/

namespace MetalNtt

theorem xor4 (a b c d : W) : (a ^^^ b) ^^^ (c ^^^ d) = (a ^^^ c) ^^^ (b ^^^ d) := by
  ext i; simp only [BitVec.getElem_xor]
  cases a[i] <;> cases b[i] <;> cases c[i] <;> cases d[i] <;> rfl

theorem xor_same (p : W) : p ^^^ p = 0#64 := by
  ext i; simp

theorem xtime_xor (a b : W) : xtime (a ^^^ b) = xtime a ^^^ xtime b := by
  unfold xtime
  rw [BitVec.msb_xor, BitVec.shiftLeft_xor_distrib]
  generalize a <<< 1 = A
  generalize b <<< 1 = B
  cases a.msb <;> cases b.msb
  · show (A ^^^ B) ^^^ 0#64 = (A ^^^ 0#64) ^^^ (B ^^^ 0#64)
    rw [xor4, xor_same, BitVec.xor_zero]
  · show (A ^^^ B) ^^^ 0x1B#64 = (A ^^^ 0#64) ^^^ (B ^^^ 0x1B#64)
    rw [xor4 A, BitVec.zero_xor]
  · show (A ^^^ B) ^^^ 0x1B#64 = (A ^^^ 0x1B#64) ^^^ (B ^^^ 0#64)
    rw [xor4 A, BitVec.xor_zero]
  · show (A ^^^ B) ^^^ 0#64 = (A ^^^ 0x1B#64) ^^^ (B ^^^ 0x1B#64)
    rw [xor4 A, xor_same]

theorem xtime_zero : xtime 0#64 = 0#64 := by decide

theorem pick_xor (c : Bool) (a b : W) : pick c (a ^^^ b) = pick c a ^^^ pick c b := by
  cases c <;> simp [pick]

theorem pick_xtime (c : Bool) (a : W) : pick c (xtime a) = xtime (pick c a) := by
  cases c <;> simp [pick, xtime_zero]

theorem base_xor (a b : W) (j : Nat) : base (a ^^^ b) j = base a j ^^^ base b j := by
  induction j with
  | zero => rfl
  | succ j ih => rw [base, base, base, ih, xtime_xor]

theorem base_zero (j : Nat) : base 0#64 j = 0#64 := by
  induction j with
  | zero => rfl
  | succ j ih => rw [base, ih, xtime_zero]

theorem base_xtime (a : W) (j : Nat) : base (xtime a) j = xtime (base a j) := by
  induction j with
  | zero => rfl
  | succ j ih => rw [base, base, ih]

theorem base_pick (c : Bool) (a : W) (j : Nat) : base (pick c a) j = pick c (base a j) := by
  cases c <;> simp [pick, base_zero]

theorem mulBits_xor_left (a b v : W) (n : Nat) :
    mulBits (a ^^^ b) v n = mulBits a v n ^^^ mulBits b v n := by
  induction n with
  | zero => simp [mulBits]
  | succ n ih => rw [mulBits, mulBits, mulBits, ih, base_xor, pick_xor, xor4]

theorem mulBits_zero_left (v : W) (n : Nat) : mulBits 0#64 v n = 0#64 := by
  induction n with
  | zero => rfl
  | succ n ih => rw [mulBits, ih, base_zero]; cases v.getLsbD n <;> simp [pick]

theorem mulBits_xtime (a v : W) (n : Nat) : mulBits (xtime a) v n = xtime (mulBits a v n) := by
  induction n with
  | zero => simp [mulBits, xtime_zero]
  | succ n ih => rw [mulBits, mulBits, ih, base_xtime, pick_xtime, xtime_xor]

theorem mulBits_base (a v : W) (j n : Nat) : mulBits (base a j) v n = base (mulBits a v n) j := by
  induction j with
  | zero => rfl
  | succ j ih => rw [base, mulBits_xtime, ih, base]

theorem mulBits_pick (c : Bool) (a v : W) (n : Nat) :
    mulBits (pick c a) v n = pick c (mulBits a v n) := by
  cases c <;> simp [pick, mulBits_zero_left]

/-- The two sums can be taken in either order. -/
theorem mulBits_swap (a v t : W) (m n : Nat) :
    mulBits (mulBits a v n) t m = mulBits (mulBits a t m) v n := by
  induction n with
  | zero => simp [mulBits, mulBits_zero_left]
  | succ n ih =>
    rw [mulBits, mulBits, mulBits_xor_left, ih, mulBits_pick, mulBits_base]

theorem base_one (j : Nat) (h : j < 64) : base 1#64 j = 1#64 <<< j := by
  induction j with
  | zero => rfl
  | succ j ih =>
    rw [base, ih (by omega)]
    unfold xtime
    have m : (1#64 <<< j).msb = false := by
      rw [BitVec.msb_eq_getLsbD_last]
      simp
      omega
    rw [m]
    rw [takeElse (by decide), BitVec.xor_zero, BitVec.shiftLeft_add]

theorem pick_bit (c : Bool) (n i : Nat) (hn : n < 64) :
    (pick c (1#64 <<< n)).getLsbD i = (c && decide (i = n)) := by
  cases c
  · simp [pick]
  · by_cases e : i = n
    · subst e; simp [pick, hn]
    · simp [pick, e]
      intro _ _
      omega

/-- Multiplying one by `v` gives `v`: the terms are the bits of `v`. -/
theorem mulBits_one (v : W) (n : Nat) (h : n ≤ 64) (i : Nat) :
    (mulBits 1#64 v n).getLsbD i = (decide (i < n) && v.getLsbD i) := by
  induction n with
  | zero => simp [mulBits]
  | succ n ih =>
    rw [mulBits, BitVec.getLsbD_xor, ih (by omega), base_one n (by omega), pick_bit _ _ _ (by omega)]
    by_cases e : i = n
    · subst e; simp
    · have : decide (i = n) = false := by simp [e]
      rw [this, Bool.and_false, Bool.xor_false]
      by_cases l : i < n
      · have : i < n + 1 := by omega
        simp [l, this]
      · have : ¬ i < n + 1 := by omega
        simp [l, this]

theorem one_mul (v : W) : mulBits 1#64 v 64 = v := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [mulBits_one v 64 (Nat.le_refl _) i]
  simp [hi]

/-- `reference::mul(v, t)` of ntt.rs: the sum of `v * x^j` over the set bits `j` of `t`. -/
def refMul (v t : W) : W := mulBits v t 64

/-- The kernel's operand order and the Rust reference's give the same product. -/
theorem mul_eq_ref (v t : W) : mul v t = refMul v t := by
  have h := mulBits_swap 1#64 v t 64 64
  rw [one_mul, one_mul] at h
  exact h.symm

/-- The table product is the Rust reference's product. -/
theorem tableMul_ref (v t : W) : tableMul v t = refMul v t := by
  rw [tableMul_eq, mul_eq_ref]

end MetalNtt
