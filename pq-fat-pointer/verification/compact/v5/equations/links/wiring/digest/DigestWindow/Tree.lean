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

theorem span (p : Path) :
    (word p 2 (by decide) / 2^48 + word p 3 (by decide) * 2^16 % 2^64) % 2^30 =
      packed p >>> 176 % 2^30 := by
  have a := bound p 0 (by decide)
  have b := bound p 1 (by decide)
  have c := bound p 2 (by decide)
  have d := bound p 3 (by decide)
  rw [packed,Nat.shiftRight_eq_div_pow]
  omega

theorem tree_ok (p : Path) :
    ∃ z, tree p = ok z ∧ z.val = packed p >>> 176 % 2^30 := by
  let a := RustEval.get p.digest ⟨2,by decide⟩
  let b := RustEval.get p.digest ⟨3,by decide⟩
  obtain ⟨x,hx,xv,_⟩ := RustYmm.of_spec (U64.ShiftRight_IScalar_spec a 48#i32
    (by decide) (by decide))
  obtain ⟨y,hy,yv,_⟩ := RustYmm.of_spec (U64.ShiftLeft_IScalar_spec b 16#i32
    (by decide) (by decide))
  change x.val = word p 2 (by decide) >>> 48 at xv
  rw [Nat.shiftLeft_eq] at yv
  change y.val = word p 3 (by decide) * 2^16 % U64.size at yv
  rw [U64.size,U64.numBits,UScalarTy.U64_numBits_eq] at yv
  rw [Nat.shiftRight_eq_div_pow] at xv
  have hv : 2^16 ∣ y.val := by rw [yv];omega
  have hl := bound p 2 (by decide)
  have h1 : 1#u64 <<< 30#i32 = ok 1073741824#u64 := rfl
  have h2 : 1073741824#u64 - 1#u64 = ok 1073741823#u64 := rfl
  refine ⟨(x ||| y) &&& 1073741823#u64,?_,?_⟩
  · have ha : Std.Array.index_usize p.digest 2#usize = ok a := RustEval.ix _ _ (by decide)
    have hb : Std.Array.index_usize p.digest 3#usize = ok b := RustEval.ix _ _ (by decide)
    rw [tree,ha,bind_ok,hx,
      bind_ok,hb,bind_ok,hy,
      bind_ok,lift,bind_ok,h1,bind_ok,h2,bind_ok]
  · rw [UScalar.val_and,UScalar.val_or,show (1073741823#u64:U64).val = 2^30-1 by rfl,
      Nat.and_two_pow_sub_one_eq_mod,Nat.or_comm,PathStep.high_low _ _ 16 hv (by omega),
      Nat.add_comm,xv,yv,span]
end
end DigestWindow
