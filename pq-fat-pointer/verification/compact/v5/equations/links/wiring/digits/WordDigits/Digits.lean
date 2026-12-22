module
public import WordDigits.Stages
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FatPointer.Wots
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 800000

theorem mask_word (bits : I32) (hs : 0 ≤ bits.val) (hl : bits.val < 64) :
    ∃ top m, 1#u128 <<< bits = ok top ∧ top - 1#u128 = ok m ∧
      m.val = 2^bits.toNat - 1 := by
  obtain ⟨top,h1,tv,_⟩ := RustYmm.of_spec (U128.ShiftLeft_IScalar_spec 1#u128 bits hs
    (by scalar_tac))
  have he : top.val = 2^bits.toNat := by
    have lt : bits.toNat < 128 := by scalar_tac
    rw [tv,Nat.shiftLeft_eq]
    change 1 * 2^bits.toNat % U128.size = _
    rw [Nat.one_mul,U128.size,U128.numBits,UScalarTy.U128_numBits_eq,
      Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) lt)]
  obtain ⟨m,hm,mv,_⟩ := RustYmm.of_spec (U128.sub_spec (x := top) (y := 1#u128)
    (by rw [he];exact Nat.two_pow_pos _))
  exact ⟨_,_,h1,hm,by rw [mv,he];rfl⟩

theorem extract (x y m : U128) (start width : Nat) (w : width < 64)
    (hy : y.val = x.val >>> start) (hm : m.val = 2^width-1) :
    (UScalar.cast .U64 (y &&& m)).val = slice x.val start width := by
  have bound := lt_trans (Nat.mod_lt y.val (Nat.two_pow_pos width))
    (Nat.pow_lt_pow_right (by decide : 1 < 2) w)
  rw [UScalar.cast_val_eq,UScalar.val_and,hm,Nat.and_two_pow_sub_one_eq_mod,
    UScalarTy.U64_numBits_eq,Nat.mod_eq_of_lt bound,hy,Nat.shiftRight_eq_div_pow,slice]

theorem last (x y : U128) (hy : y.val = x.val >>> 116) :
    (UScalar.cast .U64 y).val = slice x.val 116 12 := by
  have h : x.val < 2^128 := x.hBounds
  rw [Nat.shiftRight_eq_div_pow] at hy
  rw [UScalar.cast_val_eq,UScalarTy.U64_numBits_eq,Nat.mod_eq_of_lt (by omega),
    slice,Nat.mod_eq_of_lt (by omega),hy]

theorem digits_correct (x : U128) :
    ∃ a, digits x = ok a ∧ data a = FatPointer.Wots.digits x.val := by
  obtain ⟨p,u,hp,hu,uv⟩ := mask_word 57#i32 (by decide) (by decide)
  obtain ⟨q,v,hq,hv,vv⟩ := mask_word 35#i32 (by decide) (by decide)
  obtain ⟨r,w,hr,hw,wv⟩ := mask_word 24#i32 (by decide) (by decide)
  obtain ⟨y,hy,yv,_⟩ := RustYmm.of_spec (U128.ShiftRight_IScalar_spec x 57#i32
    (by decide) (by decide))
  obtain ⟨z,hz,zv,_⟩ := RustYmm.of_spec (U128.ShiftRight_IScalar_spec x 92#i32
    (by decide) (by decide))
  obtain ⟨t,ht,tv,_⟩ := RustYmm.of_spec (U128.ShiftRight_IScalar_spec x 116#i32
    (by decide) (by decide))
  have h0 := extract x x u 0 57 (by decide) (by simp) uv
  have h1 := extract x y v 57 35 (by decide) yv vv
  have h2 := extract x z w 92 24 (by decide) zv wv
  have h3 := last x t tv
  obtain ⟨a,ha,ad⟩ := passes_correct x.val _ _ _ _ h0 h1 h2 h3
  refine ⟨a,?_,ad⟩
  simp only [digits,hp,hu,hq,hv,hr,hw,hy,hz,ht,lift,bind_ok]
  exact ha

theorem native_unrank (x : U128) : digits x = ok (NativePlan.unrank x.val) := by
  obtain ⟨a,ha,ad⟩ := digits_correct x
  rw [ha]
  have h : data a = data (NativePlan.unrank x.val) := ad.trans (NativePlan.digits _).symm
  refine congrArg Result.ok (Std.Array.ext _ _ ?_)
  exact List.map_injective_iff.mpr (fun _ _ h => UScalar.eq_of_val_eq h) h
end
end WordDigits
