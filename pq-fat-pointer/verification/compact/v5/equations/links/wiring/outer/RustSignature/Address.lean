module
public import RustSignature.Flow
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


theorem union (a b : Nat) :
    NativePlan.word a ||| NativePlan.word b = NativePlan.word (a ||| b) := by
  change (⟨BitVec.ofNat 64 a ||| BitVec.ofNat 64 b⟩ : U64) =
    (⟨BitVec.ofNat 64 (a ||| b)⟩ : U64)
  rw [BitVec.ofNat_or]

theorem shift (x : U64) (k : I32) (h : 0 ≤ k.val) (l : k.val < 64) :
    x <<< k = ok (NativePlan.word (x.val <<< k.toNat)) := by
  obtain ⟨y,hy,hv,_⟩ := RustYmm.of_spec (U64.ShiftLeft_IScalar_spec x k h l)
  rw [hy]
  refine congrArg Result.ok (UScalar.eq_of_val_eq ?_)
  change y.val = (BitVec.ofNat 64 (x.val <<< k.toNat)).toNat
  rw [BitVec.toNat_ofNat,hv,U64.size,U64.numBits,UScalarTy.U64_numBits_eq]

theorem cast_idx (i : Idx) (h : i.val < 16) :
    (UScalar.cast .U64 i).val = i.val := by
  rw [UScalar.cast_val_eq,UScalarTy.U64_numBits_eq,Nat.mod_eq_of_lt (by omega)]

theorem plus_one (t : Idx) (h : t.val < 16) :
    ∃ u, t + 1#usize = ok u ∧ u.val = t.val + 1 := by
  obtain ⟨u,hu,uv⟩ := RustYmm.of_spec (Usize.add_spec (x:=t) (y:=1#usize) (by scalar_tac))
  exact ⟨_,hu,uv⟩

theorem mask (rem : U64) (height : U32) (hh : height.val < 16) :
    ∃ top mask rest, 1#u64 <<< height = ok top ∧ top - 1#u64 = ok mask ∧
      rem >>> height = ok rest ∧ (rem &&& mask).val = rem.val % 2^height.val ∧
      rest.val = rem.val >>> height.val := by
  obtain ⟨top,ht,tv,_⟩ := RustYmm.of_spec (UScalar.ShiftLeft_spec 1#u64 height _
    (by change height.val < 64;omega) rfl)
  have he : top.val = 2^height.val := by
    rw [tv,Nat.shiftLeft_eq,show (1#u64:U64).val = 1 by rfl,Nat.one_mul,
      show UScalar.size .U64 = 2^64 by scalar_tac,
      Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) (by omega))]
  obtain ⟨m,hm,mv,_⟩ := RustYmm.of_spec (U64.sub_spec (x:=top) (y:=1#u64)
    (by rw [he];exact Nat.two_pow_pos _))
  obtain ⟨r,hr,rv,_⟩ := RustYmm.of_spec (UScalar.ShiftRight_spec rem height
    (by change height.val < 64;omega))
  refine ⟨_,_,_,ht,hm,hr,?_,rv⟩
  rw [UScalar.val_and,mv,he,show (1#u64:U64).val = 1 by rfl,Nat.and_two_pow_sub_one_eq_mod]
end
end RustSignature
