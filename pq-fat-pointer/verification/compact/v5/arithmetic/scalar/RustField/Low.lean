module
public import RustField.Class
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField

def lane (a b i j : Nat) := (a &&& mask i) * (b &&& mask j) % 2^64

def lowBits (a b : Nat) :=
  let z0 := lane a b 0 0 ^^^ lane a b 1 3 ^^^ lane a b 2 2 ^^^ lane a b 3 1
  let z1 := lane a b 0 1 ^^^ lane a b 1 0 ^^^ lane a b 2 3 ^^^ lane a b 3 2
  let z2 := lane a b 0 2 ^^^ lane a b 1 1 ^^^ lane a b 2 0 ^^^ lane a b 3 3
  let z3 := lane a b 0 3 ^^^ lane a b 1 2 ^^^ lane a b 2 1 ^^^ lane a b 3 0
  z0 &&& mask 0 ||| z1 &&& mask 1 ||| z2 &&& mask 2 ||| z3 &&& mask 3

theorem low_eq (a b x : U64) (h : field.clmul_low a b = ok x) :
    x.val = lowBits a.val b.val := by
  have shl1 (a : U64) : a <<< 1#i32 = ok (⟨a.bv <<< 1⟩ : U64) := by rfl
  have shl2 (a : U64) : a <<< 2#i32 = ok (⟨a.bv <<< 2⟩ : U64) := by rfl
  have shl3 (a : U64) : a <<< 3#i32 = ok (⟨a.bv <<< 3⟩ : U64) := by rfl
  simp only [field.clmul_low, lift, bind_ok, field.clmul_low.M1, field.clmul_low.M2,
    field.clmul_low.M3, shl1, shl2, shl3] at h
  rw [← Result.ok_injective h]
  unfold field.clmul_low.M0
  rfl

private theorem xor_flip (a b c : Bool) : (a ^^ (b ^^ c)) = (b ^^ (a ^^ c)) := by
  rw [← Bool.xor_assoc, Bool.xor_comm a b, Bool.xor_assoc]

theorem lane_bit (a b i j k : Nat) (hk : k < 64) (hi : i < 4) (hj : j < 4)
    (h : k%4 = (i+j)%4) : (lane a b i j).testBit k = part a b 64 k j := by
  rw [lane, Nat.testBit_mod_two_pow, decide_eq_true hk, Bool.true_and,
      masked_bit _ _ _ _ _ hk hi hj h]

theorem low_bit (a b k : Nat) (hk : k < 64) :
    (lowBits a b).testBit k = (cl a b 64).testBit k := by
  rw [← parts a b 64 k hk (by decide)]
  simp only [lowBits, Nat.testBit_or, Nat.testBit_and, Nat.testBit_xor,
    mask_bit 0 k (by decide) hk, mask_bit 1 k (by decide) hk,
    mask_bit 2 k (by decide) hk, mask_bit 3 k (by decide) hk]
  rcases (show k%4=0 ∨ k%4=1 ∨ k%4=2 ∨ k%4=3 by omega) with h | h | h | h
  · simp only [h, Nat.reduceEqDiff, decide_true, decide_false, Bool.and_true, Bool.and_false,
      Bool.or_false]
    rw [lane_bit a b 0 0 k hk (by decide) (by decide) (by omega),
        lane_bit a b 1 3 k hk (by decide) (by decide) (by omega),
        lane_bit a b 2 2 k hk (by decide) (by decide) (by omega),
        lane_bit a b 3 1 k hk (by decide) (by decide) (by omega)]
    simp only [Bool.xor_assoc, Bool.xor_comm, xor_flip]
  · simp only [h, Nat.reduceEqDiff, decide_true, decide_false, Bool.and_true, Bool.and_false,
      Bool.or_false, Bool.false_or]
    rw [lane_bit a b 0 1 k hk (by decide) (by decide) (by omega),
        lane_bit a b 1 0 k hk (by decide) (by decide) (by omega),
        lane_bit a b 2 3 k hk (by decide) (by decide) (by omega),
        lane_bit a b 3 2 k hk (by decide) (by decide) (by omega)]
    simp only [Bool.xor_assoc, Bool.xor_comm, xor_flip]
  · simp only [h, Nat.reduceEqDiff, decide_true, decide_false, Bool.and_true, Bool.and_false,
      Bool.or_false, Bool.false_or]
    rw [lane_bit a b 0 2 k hk (by decide) (by decide) (by omega),
        lane_bit a b 1 1 k hk (by decide) (by decide) (by omega),
        lane_bit a b 2 0 k hk (by decide) (by decide) (by omega),
        lane_bit a b 3 3 k hk (by decide) (by decide) (by omega)]
    simp only [Bool.xor_assoc, Bool.xor_comm]
  · simp only [h, Nat.reduceEqDiff, decide_true, decide_false, Bool.and_true, Bool.and_false,
      Bool.or_false, Bool.false_or]
    rw [lane_bit a b 0 3 k hk (by decide) (by decide) (by omega),
        lane_bit a b 1 2 k hk (by decide) (by decide) (by omega),
        lane_bit a b 2 1 k hk (by decide) (by decide) (by omega),
        lane_bit a b 3 0 k hk (by decide) (by decide) (by omega)]
    simp only [Bool.xor_assoc, Bool.xor_comm]
end ScalarBridge
