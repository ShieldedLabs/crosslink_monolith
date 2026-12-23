module
import all TapeScalar
public import DigestWindow.Words
public import WordDigits.Native
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem pair (a b : U64) :
    ∃ y, UScalar.cast .U128 b <<< 64#i32 = ok y ∧
      (UScalar.cast .U128 a ||| y).val = a.val + 2^64 * b.val := by
  obtain ⟨y,hy,yv,_⟩ := RustYmm.of_spec (U128.ShiftLeft_IScalar_spec
    (UScalar.cast .U128 b) 64#i32 (by decide) (by decide))
  have ha : a.val < 2^64 := a.hBounds
  have hb : b.val < 2^64 := b.hBounds
  refine ⟨_,hy,?_⟩
  rw [Nat.shiftLeft_eq] at yv
  change y.val = (UScalar.cast .U128 b).val * 2^64 % U128.size at yv
  rw [U128.size,U128.numBits,UScalarTy.U128_numBits_eq] at yv
  rw [UScalar.val_or,yv,UScalar.cast_val_eq,UScalar.cast_val_eq,
    UScalarTy.U128_numBits_eq,
    Nat.mod_eq_of_lt (show a.val < 2^128 by omega),
    Nat.mod_eq_of_lt (show b.val < 2^128 by omega),
    Nat.mod_eq_of_lt (by omega),Nat.mul_comm b.val,Nat.or_comm,
    PathStep.high_low _ _ 64 (dvd_mul_right _ _) ha,Nat.add_comm]

theorem slice (x base r : Nat) (hr : r < 64) :
    x / 2^base % 2^128 / 2^r % 2^11 = x >>> (base+r) % 2^11 := by
  rw [←Nat.mod_mul_right_div_self]
  have dv : 2^r * 2^11 ∣ 2^128 := by
    rw [←Nat.pow_add]; exact Nat.pow_dvd_pow 2 (by omega)
  rw [Nat.mod_mod_of_dvd _ dv,Nat.mod_mul_right_div_self,
    Nat.shiftRight_eq_div_pow,Nat.pow_add,Nat.div_div_eq_div_mul]

theorem index (p : Path) (i j : Idx) (h : i.val < 3) (hj : j.val = i.val + 1) :
    ∃ a b y, Std.Array.index_usize p.digest i = ok a ∧
      Std.Array.index_usize p.digest j = ok b ∧
      UScalar.cast .U128 b <<< 64#i32 = ok y ∧
      (UScalar.cast .U128 a ||| y).val = packed p / 2^(64*i.val) % 2^128 := by
  have hi : i.val < (4#usize:Idx).val := by change i.val < 4;omega
  have hk : j.val < (4#usize:Idx).val := by change j.val < 4;omega
  obtain ⟨y,hy,hv⟩ := pair (RustEval.get p.digest ⟨_,hi⟩) (RustEval.get p.digest ⟨_,hk⟩)
  refine ⟨_,_,_,RustEval.ix _ _ hi,RustEval.ix _ _ hk,hy,?_⟩
  rw [hv,←shift p i.val h]
  change word p i.val hi + 2^64 * word p j.val hk = _
  simp only [hj]

end
end DigestWindow
