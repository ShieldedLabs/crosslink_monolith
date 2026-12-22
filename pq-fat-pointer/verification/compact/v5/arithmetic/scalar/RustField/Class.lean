module
public import RustField.Masked
@[expose] public section
namespace ScalarBridge

def mask (r : ℕ) := (1229782938247303441 <<< r) % 2^64
set_option maxRecDepth 4000 in
set_option maxHeartbeats 2000000 in
theorem mask_bits : ∀ (r : Fin 4) (i : Fin 64),
    (mask r.val).testBit i.val = decide (i.val % 4 = r.val) := by decide +kernel

theorem mask_bit (r i : ℕ) (hr : r < 4) (hi : i < 64) :
    (mask r).testBit i = decide (i % 4 = r) := mask_bits ⟨r,hr⟩ ⟨i,hi⟩

theorem mask_sparse (x r : ℕ) (hr : r < 4) : sparse (x &&& mask r) r := by
  intro i h
  rw [Nat.testBit_and, Bool.and_eq_true] at h
  have hi : i < 64 := by
    by_contra! he
    have small : mask r < 2^64 := Nat.mod_lt _ (Nat.two_pow_pos _)
    have := Nat.testBit_lt_two_pow (small.trans_le (Nat.pow_le_pow_right (by decide) he))
    simp [this] at h
  exact of_decide_eq_true ((mask_bit r i hr hi).symm.trans h.2)

def part (a b n k r : ℕ) :=
  (cl (a &&& mask ((k+4-r)%4)) (b &&& mask r) n).testBit k

theorem part_step (a b n k r : ℕ) (hk : k < 64) (hn : n < 64) (hr : r < 4) :
    part a b (n+1) k r = (part a b n k r ^^
      if n%4 = r then (if b.testBit n then a <<< n else 0).testBit k else false) := by
  unfold part
  rw [cl, Nat.testBit_xor, Nat.testBit_and, mask_bit r n hr hn]
  by_cases h : n%4 = r
  · cases hb : b.testBit n <;> simp [h, Nat.testBit_shiftLeft, Nat.testBit_and]
    by_cases g : n ≤ k
    · rw [mask_bit _ (k-n) (by omega) (by omega)]
      simp [show (k-n)%4 = (k+4-r)%4 by omega]
    · simp [g]
  · simp [h]

private theorem xor_flip (a b c : Bool) : (a ^^ (b ^^ c)) = (b ^^ (a ^^ c)) := by
  rw [← Bool.xor_assoc, Bool.xor_comm a b, Bool.xor_assoc]
theorem parts (a b n k : ℕ) (hk : k < 64) (hn : n ≤ 64) :
    (part a b n k 0 ^^ part a b n k 1 ^^ part a b n k 2 ^^ part a b n k 3) =
    (cl a b n).testBit k := by
  induction n with
  | zero => simp [part,cl]
  | succ n ih =>
    rw [cl, Nat.testBit_xor, ← ih (by omega)]
    simp only [part_step a b n k 0 hk (by omega) (by decide),
      part_step a b n k 1 hk (by omega) (by decide),
      part_step a b n k 2 hk (by omega) (by decide),
      part_step a b n k 3 hk (by omega) (by decide)]
    rcases (show n%4=0 ∨ n%4=1 ∨ n%4=2 ∨ n%4=3 by omega) with h | h | h | h <;> simp only [h, Nat.reduceEqDiff, ite_true, ite_false, Bool.false_xor, Bool.xor_assoc, Bool.xor_comm, xor_flip]

theorem masked_bit (a b k r s : ℕ) (hk : k < 64) (hr : r < 4) (hs : s < 4)
    (h : k % 4 = (r+s)%4) :
    ((a &&& mask r) * (b &&& mask s)).testBit k = part a b 64 k s := by
  have hb : (b &&& mask s) < 2^64 :=
    lt_of_le_of_lt Nat.and_le_right (Nat.mod_lt _ (Nat.two_pow_pos _))
  have hq := (sparse_step _ _ 64 k r s (mask_sparse a r hr) (mask_sparse b s hs) hs hk h).2
  unfold part
  rw [show (k+4-s)%4 = r by omega, ← hq, Nat.mod_eq_of_lt hb]

end ScalarBridge
