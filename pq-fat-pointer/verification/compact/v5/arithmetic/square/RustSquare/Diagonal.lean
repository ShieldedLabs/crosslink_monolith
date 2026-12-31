module
public import RustSquare.Spread
@[expose] public section

namespace RustSquare
open Aeneas Aeneas.Std Result ScalarBridge RustField

theorem bit_step (x k j : Nat) (hj : j ≤ k) :
    (cl x x (j+1)).testBit k =
      ((cl x x j).testBit k ^^ (x.testBit j && x.testBit (k-j))) := by
  rw [cl, Nat.testBit_xor]
  by_cases h : x.testBit j <;> simp [h, Nat.testBit_shiftLeft, hj]

/-- Pair the two outer coefficients on a fixed anti-diagonal. Off the
diagonal the equal products cancel. The only possible survivor is the
coefficient at j = k/2, when k is even. -/
theorem inner (x k i n : Nat) (h : k+1 = i + (i+n)) :
    (cl x x (i+n)).testBit k =
      ((cl x x i).testBit k ^^ (decide (k % 2 = 0) && x.testBit (k/2))) := by
  match n with
  | 0 => simp [show ¬k % 2 = 0 by omega]
  | 1 =>
    rw [bit_step x k i (by omega), show k-i=i by omega, show k/2=i by omega]
    simp [show k%2=0 by omega]
  | n+2 =>
    rw [show i+(n+2)=i+1+n+1 by omega, bit_step x k (i+1+n) (by omega),
      inner x k (i+1) n (by omega), bit_step x k i (by omega),
      show k-(i+1+n)=i by omega, show k-i=i+1+n by omega]
    generalize (cl x x i).testBit k = a
    generalize x.testBit i = b
    generalize x.testBit (i+1+n) = c
    generalize (decide (k % 2 = 0) && x.testBit (k/2)) = d
    cases a <;> cases b <;> cases c <;> cases d <;> rfl
termination_by n

theorem outside (x : U64) (k a n : Nat) (h : a ≥ 64 ∨ a > k) :
    (cl x.val x.val (a+n)).testBit k = (cl x.val x.val a).testBit k := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [← Nat.add_assoc, cl, Nat.testBit_xor, ih]
    rcases h with h|h
    · have hi : x.val.testBit (a+n) = false := Nat.testBit_lt_two_pow
        (x.bv.isLt.trans_le (Nat.pow_le_pow_right (by decide) (by omega)))
      simp [hi]
    · split <;> simp [Nat.testBit_shiftLeft, show ¬k ≥ a+n by omega]

theorem diagonal (x : U64) (k : Nat) :
    (cl x.val x.val 64).testBit k =
      (decide (k % 2 = 0) && x.val.testBit (k/2)) := by
  rw [← outside x k 64 (k+1) (by omega), Nat.add_comm 64, outside x k (k+1) 64 (by omega)]
  simpa [cl] using inner x.val k 0 (k+1) (by omega)

theorem spread_product (x : U64) : RustSquare.field.spread x = ok (product x x) := by
  rw [spread_ok]
  congr 1
  apply UScalar.eq_of_val_eq
  change (spreadBits x.bv).toNat = (product x x).bv.toNat
  apply congrArg BitVec.toNat
  rw [product_eq]
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [BitVec.getLsbD_ofNat, decide_eq_true hi, Bool.true_and, diagonal]
  rw [spread_routed x.bv i hi]
  unfold route
  split
  · rename_i h
    simp [show i % 2 = 0 by omega, show i % 1 = 0 by omega, read]
    rfl
  · simp [show ¬i % 2 = 0 by omega, read]

end RustSquare
