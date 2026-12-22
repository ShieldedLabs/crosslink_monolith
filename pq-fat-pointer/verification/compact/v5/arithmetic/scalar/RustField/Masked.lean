module
public import RustField.Base
@[expose] public section
namespace ScalarBridge

def cl (a b : Nat) : Nat → Nat
  | 0 => 0
  | n+1 => cl a b n ^^^ (if b.testBit n then a <<< n else 0)

def sparse (x r : Nat) : Prop := ∀ i, x.testBit i = true → i % 4 = r

theorem mod_succ (x i : Nat) :
    x % 2^(i+1) = x % 2^i + if x.testBit i then 2^i else 0 := by
  rw [pow_succ, ← Nat.mod_add_div (x % (2^i*2)) (2^i),
    Nat.mod_mod_of_dvd _ (dvd_mul_right ..), Nat.mod_mul_right_div_self,
    Nat.testBit_eq_decide_div_mod_eq]
  split
  · rename_i h
    rw [of_decide_eq_true h, Nat.mul_one]
  · rename_i h
    simp only [decide_eq_true_eq] at h
    have hz : x / 2^i % 2 = 0 := by omega
    rw [hz, Nat.mul_zero]

theorem sparse_bound (x k : Nat) (hx : sparse x (k % 4)) :
    15 * (x % 2^k) < 2^k := by
  induction k using Nat.strong_induction_on with
  | h k ih =>
    by_cases hk : k < 4
    · have z : x % 2^k = 0 := by
        apply Nat.eq_of_testBit_eq
        intro i
        simp only [Nat.testBit_mod_two_pow, Nat.zero_testBit, Bool.and_eq_false_imp,
          decide_eq_true_eq]
        intro hi
        by_contra! hb
        have := hx i (by simpa using hb)
        omega
      rw [z, Nat.mul_zero]
      exact Nat.two_pow_pos _
    obtain ⟨j, rfl⟩ : ∃ j, k = j+4 := ⟨k-4, by omega⟩
    have skip (i : Nat) (hi : 0 < i) (hi' : i < 4) : x.testBit (j+i) = false := by
      by_contra! h
      have := hx (j+i) (by simpa using h)
      omega
    have small := ih j (by omega) (by simpa [sparse] using hx)
    rw [mod_succ x (j+3), mod_succ x (j+2), mod_succ x (j+1), mod_succ x j,
      skip 1 (by decide) (by decide), skip 2 (by decide) (by decide),
      skip 3 (by decide) (by decide), pow_add 2 j 4]
    simp only [Bool.false_eq_true, ite_false, Nat.add_zero, show 2^4=16 by rfl]
    split <;> omega

theorem bit_add (x y k : Nat) (h : x % 2^k + y % 2^k < 2^k) :
    (x+y).testBit k = (x.testBit k ^^ y.testBit k) := by
  simp only [Nat.testBit_eq_decide_div_mod_eq, Nat.add_div (Nat.two_pow_pos k) (a := x) (b := y),
    ite_eq_right (Nat.not_le.mpr h), Nat.add_zero]
  generalize x / 2^k = a
  generalize y / 2^k = b
  cases ha : decide (a%2 = 1) <;> cases hb : decide (b%2=1) <;> simp at ha hb ⊢ <;> omega

def count (n s : Nat) : Nat := (min n 60 + (3-s))/4

theorem sparse_step (a b n k r s : Nat)
    (ha : sparse a r) (hb : sparse b s) (hs : s < 4)
    (hk : k < 64) (he : k%4 = (r+s)%4) :
    15 * (a * (b % 2^n) % 2^k) ≤ count n s * (2^k - 1) ∧
    (a * (b % 2^n)).testBit k = (cl a b n).testBit k := by
  induction n with
  | zero => simp [cl, Nat.mod_one]
  | succ n ih =>
    rw [mod_succ, cl]
    cases hn : b.testBit n with
    | false =>
      simp only [Bool.false_eq_true, ite_false, Nat.add_zero, Nat.xor_zero]
      exact ⟨ih.1.trans (Nat.mul_le_mul_right _ (by unfold count; omega)), ih.2⟩
    | true =>
      simp only [ite_true, Nat.mul_add, ← Nat.shiftLeft_eq]
      have ns := hb n hn
      have sp : sparse (a <<< n) (k%4) := by
        intro i h
        rw [Nat.testBit_shiftLeft, Bool.and_eq_true, decide_eq_true_eq] at h
        have := ha _ h.2
        omega
      have newTerm : 15 * ((a <<< n) % 2^k) ≤ (count (n+1) s - count n s) * (2^k-1) := by
        by_cases hn : n < 60
        · rw [show count (n+1) s - count n s = 1 by unfold count; omega, one_mul]
          exact Nat.le_sub_one_of_lt (sparse_bound _ _ sp)
        · have z : (a <<< n) % 2^k = 0 := by
            apply Nat.eq_of_testBit_eq
            intro i
            rw [Nat.testBit_mod_two_pow, Nat.zero_testBit]
            by_contra! h
            have hh := Bool.eq_true_of_not_eq_false h
            rw [Bool.and_eq_true] at hh
            have ht := hh.2
            have hi := of_decide_eq_true hh.1
            have := sp _ ht
            simp only [Nat.testBit_shiftLeft, Bool.and_eq_true, decide_eq_true_eq] at ht
            omega
          rw [z, mul_zero]
          omega
      have nle : count n s ≤ count (n+1) s := by unfold count; omega
      have sum := Nat.add_le_add ih.1 newTerm
      rw [← Nat.mul_add, ← Nat.add_mul, Nat.add_sub_of_le nle] at sum
      have cap := sum.trans (Nat.mul_le_mul_right _ (show count (n+1) s ≤ 15 by unfold count; omega))
      have small : a * (b % 2^n) % 2^k + (a <<< n) % 2^k < 2^k := by
        have := Nat.two_pow_pos k
        omega
      rw [Nat.add_mod, Nat.mod_eq_of_lt small, bit_add _ _ _ small, ih.2, Nat.testBit_xor]
      exact ⟨sum,rfl⟩
end ScalarBridge
