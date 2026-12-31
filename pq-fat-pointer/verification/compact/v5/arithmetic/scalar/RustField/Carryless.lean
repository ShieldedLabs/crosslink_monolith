module
public import RustField.Low
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField

def rev (x : U64) : U64 := ⟨x.bv.reverse⟩

theorem rev_bit (x : U64) (i : ℕ) :
    (rev x).val.testBit i = (decide (i < 64) && x.val.testBit (63-i)) :=
  BitVec.getLsbD_reverse

theorem cl_last (x : U64) (b n : ℕ) (hn : n ≤ 64) :
    (cl x.val b n).testBit 127 = false := by
  induction n with
  | zero => simp [cl]
  | succ n ih =>
    rw [cl, Nat.testBit_xor, ih (by omega)]
    have h : x.val.testBit (127-n) = false := Nat.testBit_lt_two_pow (x.bv.isLt.trans_le
      (Nat.pow_le_pow_right (by decide) (by omega)))
    split
    · rw [Nat.testBit_shiftLeft, h]
      simp
    · simp

theorem mirror_term (x y : U64) (i k : ℕ) (hi : i < 64) (hk : 64 ≤ k) (hk' : k < 127) :
    (if y.val.testBit i then x.val <<< i else 0).testBit k =
    (if (rev y).val.testBit (63-i) then (rev x).val <<< (63-i) else 0).testBit (126-k) := by
  rw [rev_bit, show 63-(63-i)=i by omega, decide_eq_true (by omega : 63-i < 64), Bool.true_and]
  split
  · rw [Nat.testBit_shiftLeft, Nat.testBit_shiftLeft, rev_bit]
    by_cases he : k-i < 64
    · simp [show k ≥ i by omega, show 126-k ≥ 63-i by omega, show 126-k-(63-i)<64 by omega,
        show 63-(126-k-(63-i)) = k-i by omega]
    · have off : x.val.testBit (k-i) = false := Nat.testBit_lt_two_pow
        (x.bv.isLt.trans_le (Nat.pow_le_pow_right (by decide) (by omega)))
      simp [off, show ¬126-k ≥ 63-i by omega]
  · simp

theorem mirror (x y : U64) (k : ℕ) (hk : 64 ≤ k) (hk' : k < 127) :
    (cl x.val y.val 64).testBit k =
    (cl (rev x).val (rev y).val 64).testBit (126-k) := by
  have inv (i : ℕ) (hi : i ≤ 64) :
      ((cl x.val y.val i).testBit k ^^
        (cl (rev x).val (rev y).val (64-i)).testBit (126-k)) =
      (cl (rev x).val (rev y).val 64).testBit (126-k) := by
    induction i with
    | zero => simp [cl]
    | succ i ih =>
      specialize ih (by omega)
      rw [show 64-i = (63-i)+1 by omega, cl.eq_2 _ _ (63-i), Nat.testBit_xor] at ih
      rw [cl.eq_2 x.val, Nat.testBit_xor, mirror_term x y i k (by omega) hk hk',
        show 64-(i+1)=63-i by omega, Bool.xor_assoc, Bool.xor_comm _ ((cl _ _ _).testBit _)]
      exact ih
  simpa only [show 64-64=0 by rfl, cl.eq_1, Nat.zero_testBit, Bool.xor_false] using inv 64 le_rfl

theorem low_at (a b x : U64) (h : field.clmul_low a b = ok x) (k : ℕ) (hk : k < 64) :
    x.val.testBit k = (cl a.val b.val 64).testBit k :=
  (congrArg (fun t : ℕ => t.testBit k) (low_eq a b x h)).trans (low_bit a.val b.val k hk)

def joined (lo hi : U64) : U128 :=
  ⟨((hi.bv.reverse >>> 1).setWidth 128 <<< 64) ||| lo.bv.setWidth 128⟩

theorem joined_ok (x y lo hi : U64)
    (hl : field.clmul_low x y = ok lo) (hh : field.clmul_low (rev x) (rev y) = ok hi) :
    product x y = joined lo hi := by
  apply Result.ok_injective
  rw [← product_ok]
  have shl (a : U128) : a <<< 64#i32 = ok (⟨a.bv <<< 64⟩ : U128) := rfl
  have shr (a : U64) : a >>> 1#i32 = ok (⟨a.bv >>> 1⟩ : U64) := rfl
  unfold rev at hh
  simp only [field.clmul, core.num.U64.reverse_bits, hl, hh, lift, bind_ok, shr, shl]
  rfl

theorem joined_bit (lo hi : U64) (i : ℕ) (h : i < 128) :
    (joined lo hi).bv.getLsbD i =
      if i < 64 then lo.val.testBit i else if i < 127 then hi.val.testBit (126-i) else false := by
  change (((hi.bv.reverse >>> 1).setWidth 128 <<< 64) ||| lo.bv.setWidth 128).getLsbD i = _
  rw [BitVec.getLsbD_or, BitVec.getLsbD_shiftLeft, BitVec.getLsbD_setWidth,
    BitVec.getLsbD_ushiftRight, BitVec.getLsbD_reverse, BitVec.getMsbD, BitVec.getLsbD_setWidth]
  have loff (hl : ¬i < 64) : lo.bv.getLsbD i = false := Nat.testBit_lt_two_pow
    (lo.bv.isLt.trans_le (Nat.pow_le_pow_right (by decide) (by omega)))
  split
  · rename_i hl
    simp [h,hl]
    rfl
  · rename_i hl
    rw [loff hl]
    split
    · rename_i hu
      simp [h,hl,show i-64<128 by omega,show 1+(i-64)<64 by omega,show 64-1-(1+(i-64))=126-i by omega]
      rfl
    · simp [show ¬1+(i-64)<64 by omega]

theorem product_eq (x y : U64) :
    (product x y).bv = BitVec.ofNat 128 (cl x.val y.val 64) := by
  obtain ⟨lo, hl⟩ := low_total x y
  obtain ⟨hi, hh⟩ := low_total (rev x) (rev y)
  rw [joined_ok _ _ _ _ hl hh]
  apply BitVec.eq_of_getLsbD_eq
  intro i h
  rw [joined_bit _ _ i h, BitVec.getLsbD_ofNat, decide_eq_true h, Bool.true_and]
  split
  · exact low_at _ _ _ hl i (by omega)
  · split
    · rw [low_at _ _ _ hh (126-i) (by omega), mirror x y i (by omega) (by omega)]
    · rw [show i=127 by omega, cl_last x y.val 64 le_rfl]
end ScalarBridge
