module
public import RustNeon.Funs
@[expose] public section
namespace RustNeon
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.arm_shared.neon
open _root_.core.core_arch.arm_shared.neon.generated
open _root_.core.core_arch.aarch64.neon.generated
open field.gf2_64x3.aarch64
noncomputable section

def pair (x : U128) : uint64x2_t :=
  (⟨x.bv.setWidth 64⟩, ⟨(x.bv >>> 64).setWidth 64⟩)

theorem lo_eq (a b : uint64x2_t) : lo a b = ok (pair (RustField.product a.1 b.1)) := by
  have lane (x : uint64x2_t) : vgetq_lane_u64 0#i32 x = ok x.1 := rfl
  simp only [lo, lane, bind_ok, vmull_p64, ← product_eq, core.intrinsics.transmute, pair]

theorem hi_eq (a b : uint64x2_t) : hi a b = ok (pair (RustField.product a.2 b.2)) := by
  simp only [hi, vreinterpretq_p64_u64, bind_ok, vmull_high_p64, vmull_p64,
    ← product_eq, core.intrinsics.transmute, pair]

theorem cl27 (a : ℕ) :
    cl a 27 64 = (a ^^^ (a <<< 1) ^^^ (a <<< 3) ^^^ (a <<< 4)) := by
  have tail (n : ℕ) : cl a 27 (n + 5) = cl a 27 5 := by
    induction n with
    | zero => rfl
    | succ n ih =>
      have h : Nat.testBit 27 (n + 5) = false :=
        Nat.testBit_lt_two_pow (lt_of_lt_of_le (by decide : 27 < 2^5)
          (Nat.pow_le_pow_right (by decide) (by omega)))
      rw [show n+1+5=n+5+1 by omega, cl, h, ih]
      simp
  rw [show 64 = 59+5 by rfl, tail]
  simp [cl, Nat.testBit]

def spill (x : BitVec 64) : BitVec 64 := (x >>> 63) ^^^ (x >>> 61) ^^^ (x >>> 60)
def low27 (x : BitVec 64) : BitVec 64 := x ^^^ (x <<< 1) ^^^ (x <<< 3) ^^^ (x <<< 4)

theorem product27_low (a : U64) :
    (pair (RustField.product a 27#u64)).1.bv = low27 a.bv := by
  change (RustField.product a 27#u64).bv.setWidth 64 = _
  rw [product_eq, show (27#u64 : U64).val = 27 by rfl, cl27]
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ofNat, Nat.testBit_xor,
    Nat.testBit_shiftLeft, low27, BitVec.getLsbD_xor, BitVec.getLsbD_shiftLeft]
  simp only [UScalar.val, BitVec.getLsbD, hi, show i<128 by omega, decide_true, Bool.true_and]
  grind

theorem product27_high (a : U64) :
    (pair (RustField.product a 27#u64)).2.bv = spill a.bv := by
  change ((RustField.product a 27#u64).bv >>> 64).setWidth 64 = _
  rw [product_eq, show (27#u64 : U64).val = 27 by rfl, cl27]
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_setWidth, BitVec.getLsbD_ushiftRight,
    BitVec.getLsbD_ofNat, Nat.testBit_xor, Nat.testBit_shiftLeft, spill,
    BitVec.getLsbD_xor]
  simp only [UScalar.val, BitVec.getLsbD]
  have high : a.bv.toNat.testBit (64+i) = false := Nat.testBit_lt_two_pow (a.bv.isLt.trans_le (Nat.pow_le_pow_right (by decide) (by omega : 64 ≤ 64+i)))
  simp only [high, hi, Bool.false_bne, decide_true, Bool.true_and, show 64+i < 128 by omega, show 64+i-1=63+i by omega, show 64+i-3=61+i by omega,
    show 64+i-4=60+i by omega, show 64+i ≥ 4 by omega, show 64+i ≥ 3 by omega, show 64+i ≥ 1 by omega]

def laneReduce (d : uint64x2_t) : uint64x2_t :=
  let t := pair (RustField.product d.2 27#u64)
  let u := pair (RustField.product t.2 27#u64)
  (d.1 ^^^ t.1 ^^^ u.1,d.2 ^^^ t.2 ^^^ u.2)

theorem lane_eq (a : uint64x2_t) :
    reduce_lane a (27#u64,27#u64) = ok (laneReduce a) := by
  simp only [reduce_lane, hi_eq, bind_ok, xor3, field.neon.xor3_u64, veor3q_u64, laneReduce]

theorem reduced_eq (x : U128) : (laneReduce (pair x)).1 = RustField.reduced x := by
  apply UScalar.eq_of_val_eq
  simp only [laneReduce, UScalar.val, UScalar.bv_xor, product27_low, product27_high]
  apply congrArg BitVec.toNat
  have mk (a : BitVec 64) : (⟨a⟩ : U64).bv = a := rfl
  simp only [mk, low27, pair, RustField.reduced, RustField.reduceBits, spill, BitVec.shiftLeft_xor_distrib]
  ac_rfl
end
end RustNeon
