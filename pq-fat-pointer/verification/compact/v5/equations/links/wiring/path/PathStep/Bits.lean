module
public import PathStep.Funs
public import Call.Correct
@[expose] public section
namespace PathStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval
noncomputable section

def eval : Wiring Evaluation := ⟨apply_zero, apply_key, apply_fix, apply_copy⟩

def pass (b : Builder Evaluation) : RustCall.Builder Evaluation := ⟨b.sink,b.key,b.next⟩
def back (b : RustCall.Builder Evaluation) : Builder Evaluation := ⟨b.sink,b.key,b.next⟩

theorem call_eq (b : Builder Evaluation) (v : U64) (n : Idx) :
    b.call eval v n =
      (do let r ← RustCall.root RustCall.evaluation (pass b) v n
          ok (r.1,back r.2)) := by
  simp only [Builder.call,RustCall.root,RustCall.Builder.call,eval,RustCall.evaluation,
    pass,back,Std.bind_assoc,bind_ok]
  rfl

def half (x : U64) : U64 := ⟨x.bv >>> 1⟩

theorem half_eq (x : U64) : x >>> 1#i32 = ok (half x) := rfl
theorem half_val (x : U64) : (half x).val = x.val >>> 1 := rfl

theorem high_low (a b n : Nat) (ha : 2^n ∣ a) (hb : b < 2^n) :
    a ||| b = a + b := by
  obtain ⟨q,rfl⟩ := ha
  exact (Nat.two_pow_add_eq_or_of_lt hb q).symm

theorem counter (base index : U64) (shift h : U32)
    (align : 2^(shift.val+4) ∣ base.val) (hs : shift.val ≤ 14) (hh : h.val < 16)
    (hi : index.val < 2^shift.val) :
    ∃ bits, core.convert.num.FromU64U32.from h <<< shift = ok bits ∧
      (base ||| bits ||| half index).val = base.val + h.val*2^shift.val + (index.val >>> 1) := by
  have hv : (core.convert.num.FromU64U32.from h).val = h.val := by
    change (h.bv.setWidth 64).toNat = _
    rw [BitVec.toNat_setWidth,UScalar.bv_toNat,Nat.mod_eq_of_lt (by omega)]
  obtain ⟨bits,hb,bv,_⟩ := RustYmm.of_spec (UScalar.ShiftLeft_spec
    (core.convert.num.FromU64U32.from h) shift _ (by change shift.val < 64; omega) rfl)
  have lt : h.val * 2^shift.val < 2^(shift.val+4) := by
    rw [Nat.pow_add,Nat.mul_comm]
    exact Nat.mul_lt_mul_of_pos_left hh (Nat.two_pow_pos _)
  have bound : h.val * 2^shift.val < 2^64 :=
    lt_trans lt (Nat.pow_lt_pow_right (by decide) (by omega))
  rw [hv,Nat.shiftLeft_eq,show UScalar.size .U64 = 2^64 by scalar_tac,Nat.mod_eq_of_lt bound] at bv
  refine ⟨bits,hb,?_⟩
  have b1 : 2^shift.val ∣ base.val := dvd_trans (by rw [Nat.pow_add]; exact dvd_mul_right _ _) align
  have b2 := Nat.dvd_add b1 (dvd_mul_left (2^shift.val) h.val)
  rw [UScalar.val_or,UScalar.val_or,half_val,bv,high_low _ _ _ align lt,
    high_low _ _ _ b2 (lt_of_le_of_lt (Nat.shiftRight_le _ _) hi)]

theorem word_side (x : U64) :
    ∃ v j : Idx, 2#usize * UScalar.cast .Usize (x &&& 1#u64) = ok v ∧
      4#usize + v = ok j ∧ j.val = (if x.val.testBit 0 then 6 else 4) := by
  have bit : (x &&& 1#u64).val = x.val%2 := by
    rw [UScalar.val_and,show (1#u64:U64).val = 1 by rfl,Nat.and_one_is_mod]
  let a := UScalar.cast .Usize (x &&& 1#u64)
  have av : a.val = x.val%2 := by
    unfold a
    rw [UScalar.cast_val_mod_pow_of_inBounds_eq _ _ (by scalar_tac)]
    exact bit
  have bm : (2#usize : Idx).val * a.val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨v,hv,vv⟩ := RustYmm.of_spec (UScalar.mul_spec bm)
  change v.val = 2*a.val at vv
  have ba : (4#usize : Idx).val + v.val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨j,hj,jv⟩ := RustYmm.of_spec (UScalar.add_spec ba)
  change j.val = 4+v.val at jv
  refine ⟨_,_,hv,hj,?_⟩
  simp only [Nat.testBit_zero,decide_eq_true_eq]
  split <;> omega
end
end PathStep
