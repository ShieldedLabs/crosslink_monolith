module
import all TapeBufferReader
import all ReaderGeometry
public import RustGeometry
import all Aeneas.Std.Scalar.SaturatingOps
public import RustLayout.Funs

/-!
Bounded arithmetic used by the production shape methods. The compiled
next_power_of_two checks a signed range and performs a wrapping shift.
Below the supported call bound neither failure nor wraparound is possible.
-/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP
set_option maxHeartbeats 1300000

private theorem clz (x : U64) (nz : x.val ≠ 0) :
    (core.num.U64.leading_zeros x).val = 64 - x.val.log2 - 1 := by
  have nonzero : x.bv ≠ 0 := by
    intro h
    apply nz
    simp [UScalar.val,h]
  change (BitVec.ofNat 32 (Aeneas.Std.BitVec.leadingZeros x.bv)).toNat = _
  rw [BitVec.toNat_ofNat,Aeneas.Std.BitVec.leadingZeros,ite_eq_right nonzero,
    UScalar.bv_toNat,←Nat.log2_eq_log_two]
  exact Nat.mod_eq_of_lt (by omega)

private theorem shift (exp : U32) (small : exp.val < System.Platform.numBits) :
    (Usize.wrapping_shl 1#usize exp).val = 2^exp.val := by
  change (Usize.wrapping_shl 1#usize exp).bv.toNat = _
  rw [Usize.wrapping_shl_bv_eq,Nat.mod_eq_of_lt small]
  change ((1#usize).bv <<< exp.val).toNat = _
  rw [BitVec.toNat_shiftLeft,Nat.shiftLeft_eq]
  change 1 * 2^exp.val % 2^System.Platform.numBits = _
  rw [Nat.one_mul,Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) small)]

theorem power (x : Usize) (lo : 2 ≤ x.val) (hi : x.val ≤ 2^20) :
    RustLayout.core.num.Usize.next_power_of_two x ⦃ y =>
      y.val = 2^((x.val-1).log2 + 1) ⦄ := by
  let m := core.num.Usize.saturating_sub x 1#usize
  have minus : m.val = x.val-1 := by
    change (BitVec.ofNat UScalarTy.Usize.numBits (max 0 (x.val - 1))).toNat = _
    rw [BitVec.toNat_ofNat,Nat.max_eq_right (Nat.zero_le _)]
    exact Nat.mod_eq_of_lt (lt_of_le_of_lt (Nat.sub_le _ _) x.hBounds)
  have range : (m.val : Int) ≤ IScalar.max .Isize := by
    have room : (2^20 : Int) ≤ IScalar.max .Isize := by
      rw [IScalar.max_def,IScalarTy.Isize_numBits_eq]
      cases System.Platform.numBits_eq <;> simp [*]
    omega
  have enough : m.val ≤ UScalar.max .U64 := by
    rw [UScalar.max_UScalarTy_U64_eq,U64.max_eq]
    omega
  have top : (x.val-1).log2 < 20 := (Nat.log2_lt (by omega)).mpr (by omega)
  unfold RustLayout.core.num.Usize.next_power_of_two RustLayout.core.intrinsics.saturating_sub
  rw [bind_ok]
  apply spec_bind (UScalar.hcast_inBounds_spec .Isize m range)
  intro sign signed
  have good : sign ≥ 0#isize := by scalar_tac
  rw [(massert_ok _).mpr good,bind_ok]
  apply spec_bind (UScalar.cast_inBounds_spec .U64 m enough)
  intro v hv
  have leading := clz v (by omega)
  let exp := U32.wrapping_sub 64#u32 (core.num.U64.leading_zeros v)
  have bit : exp.val = (x.val-1).log2 + 1 := by
    unfold exp
    rw [U32.wrapping_sub_val_eq,UScalar.size_def]
    change (64 + (4294967296 - (core.num.U64.leading_zeros v).val)) % 4294967296 = _
    rw [leading,hv,minus]
    omega
  have sml : exp.val < System.Platform.numBits := by
    cases System.Platform.numBits_eq <;> omega
  simp only [RustLayout.core.intrinsics.ctlz,bind_ok,lift,spec_ok]
  exact (shift exp sml).trans (congrArg (fun i : Nat => 2^i) bit)

theorem logarithm (x : Usize) (nz : x.val ≠ 0) :
    RustLayout.core.num.Usize.ilog2 x ⦃ y => y.val = x.val.log2 ⦄ := by
  have positive : x ≠ 0#usize := by rintro rfl; exact nz rfl
  have width : core.num.Usize.BITS.val = System.Platform.numBits := by simp [core.num.Usize.BITS]
  have bits : 32 ≤ System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have top : x.val.log2 < System.Platform.numBits := (Nat.log2_lt nz).mpr x.hBounds
  have lead := ReaderGeometry.leading x nz
  unfold RustLayout.core.num.Usize.ilog2
  rw [(massert_ok _).mpr positive,bind_ok]
  apply spec_bind (U32.sub_spec (x := core.num.Usize.BITS) (y := 1#u32) (by scalar_tac))
  intro k hk
  have eq : k.val = System.Platform.numBits - 1 := by rw [hk.1,width]; rfl
  apply spec_mono (U32.sub_spec (x := k) (y := core.num.Usize.leading_zeros x) (by omega))
  intro v hv
  omega

/-- The expression used by the second pass returns the exact same
    machine word as the extracted first-pass ceiling logarithm. -/
theorem rounded_log (x : Usize) (lo : 2 ≤ x.val) (hi : x.val ≤ 2^20) :
    ∃ p y, RustLayout.core.num.Usize.next_power_of_two x = ok p ∧
      RustLayout.core.num.Usize.ilog2 p = ok y ∧
      RustGeometry.ceil_log x = ok (UScalar.cast .Usize y) ∧
      (UScalar.cast .Usize y).val = (x.val-1).log2 + 1 := by
  obtain ⟨p,np,rounded⟩ := TapeBufferReader.found (power x lo hi)
  obtain ⟨y,ilog,hy⟩ := TapeBufferReader.found (logarithm p (by rw [rounded]; simp))
  obtain ⟨z,run,hz⟩ := TapeBufferReader.found (ReaderGeometry.ceil_log x lo)
  have e : (UScalar.cast .Usize y).val = (x.val-1).log2 + 1 := by
    rw [U32.cast_Usize_val_eq,hy,rounded,Nat.log2_two_pow]
  exact ⟨p,y,np,ilog,run.trans (congrArg ok (UScalar.eq_of_val_eq (hz.trans e.symm))),e⟩

theorem floor_ten (x : Usize) :
    (core.cmp.impls.OrdUsize.max x 10#usize).val = max 10 x.val := by
  rw [core.cmp.impls.OrdUsize.max_val,Nat.max_comm]
  rfl

end Compact.Portable.NativeExit.Layout
