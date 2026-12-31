module
public import RustField.Reduce
public import RustField.Extension
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField FlatProtocol FlatProtocol.Algebra

def red (x : Nat) : Nat := (reduceBits (BitVec.ofNat 128 x)).toNat

theorem red_low (x : Nat) (hx : x < 2^64) : red x = x := by
  have hi : ((BitVec.ofNat 128 x >>> 64).setWidth 64) = 0 := by
    apply BitVec.eq_of_getLsbD_eq
    intro i _
    rw [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight, BitVec.getLsbD_ofNat,
      Nat.testBit_lt_two_pow (hx.trans_le (Nat.pow_le_pow_right (by decide) (by omega : 64 ≤ 64+i)))]
    simp
  simp only [red, reduceBits, hi]
  simp [BitVec.toNat_ofNat]

theorem red_xor (x y : Nat) : red (x ^^^ y) = (red x ^^^ red y) := by
  rw [red, BitVec.ofNat_xor, reduce_xor, BitVec.toNat_xor]
  rfl

theorem red_step (x i : Nat) (hx : x < 2^64) (hi : i < 64) :
    red (x <<< (i+1)) = timesX (red (x <<< i)) := by
  have zero : (BitVec.ofNat 128 (x <<< i)).getLsbD 127 = false := by
    rw [BitVec.getLsbD_ofNat, Nat.testBit_shiftLeft,
      Nat.testBit_lt_two_pow (hx.trans_le (Nat.pow_le_pow_right (by decide) (by omega : 64 ≤ 127-i)))]
    simp
  have shift : BitVec.ofNat 128 (x <<< i <<< 1) = (BitVec.ofNat 128 (x <<< i) <<< 1) := by
    apply BitVec.eq_of_getLsbD_eq
    intro j hj
    rw [BitVec.getLsbD_shiftLeft, BitVec.getLsbD_ofNat, BitVec.getLsbD_ofNat, Nat.testBit_shiftLeft]
    simp [hj, show j-1<128 by omega]
    cases j <;> simp
  rw [Nat.shiftLeft_add, red, shift, shift_reduce _ zero, xtime_nat]
  rfl

def stage (a b n : Nat) :=
  (List.range n).foldl (fun (p : Nat × Nat) i =>
    (timesX p.1, if b.testBit i then p.2 ^^^ p.1 else p.2)) (a,0)

theorem invariant (a b n : Nat) (ha : a < 2^64) (hn : n ≤ 64) :
    stage a b n = (red (a <<< n), red (cl a b n)) := by
  induction n with
  | zero =>
    rw [cl, Nat.shiftLeft_zero, red_low _ ha, red_low 0 (by decide)]
    rfl
  | succ n ih =>
    simp only [stage, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    unfold stage at ih
    rw [ih (by omega), red_step _ _ ha (by omega), cl, red_xor]
    split <;> simp [red_low 0 (by decide)]

theorem base_correct : BaseCorrect := by
  intro a b
  have hv : a.val < 2^64 := a.bv.isLt
  have h := congrArg Prod.snd (invariant a.val b.val 64 hv le_rfl)
  change Algebra.kmul a.val b.val = red (cl a.val b.val 64) at h
  change (reduceBits (product a b).bv).toNat = _
  rw [product_eq, h]
  rfl

theorem extension_correct (a b : E) :
    ∃ r, RustField.mul a b = ok r ∧ scalar r = Algebra.mul (scalar a) (scalar b) :=
  mul_correct base_correct a b

end ScalarBridge
