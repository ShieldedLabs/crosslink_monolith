module
public import RustWide.Funs
public import RustField.Equations
@[expose] public section
namespace RustWide
open Aeneas Aeneas.Std Result ScalarBridge
open field.gf2_64x3
open FlatProtocol
noncomputable section

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩
def ofE (a : E) : F192 := ⟨a.c0,a.c1,a.c2⟩

private theorem i0 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 0#usize = ok a := rfl
private theorem i1 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 1#usize = ok b := rfl
private theorem i2 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 2#usize = ok c := rfl
private theorem lo {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 0#usize = ok a := rfl
private theorem hi {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 1#usize = ok b := rfl

theorem map3 {T U : Type} (f : core.ops.function.FnMut Unit T U) (g : T → U)
    (h : ∀ x, f.call_mut () x = ok (g x, ())) (a b c : T) :
    core.array.Array.map f (Std.Array.make 3#usize [a,b,c]) () =
    ok (Std.Array.make 3#usize [g a,g b,g c]) := by
  have vals : (Std.Array.make 3#usize [a,b,c]).val = [a,b,c] := rfl
  simp only [core.array.Array.map, vals, applyAll, h, bind_ok]
  rfl

def split64 (x : U128) : Std.Array U64 2#usize :=
  Std.Array.make 2#usize [⟨x.bv.setWidth 64⟩, ⟨(x.bv >>> 64).setWidth 64⟩]

theorem split_map (a b c : U128) :
    F192Unreduced.from_wide (Std.Array.make 3#usize [a,b,c]) =
    ok ⟨Std.Array.make 3#usize [split64 a, split64 b, split64 c]⟩ := by
  let f := F192Unreduced.from_wide.closure.Insts.CoreOpsFunctionFnMutTupleU128ArrayU642
  have h (x : U128) : f.call_mut () x = ok (split64 x, ()) := by
    have shift (a : U128) : a >>> 64#i32 = ok (⟨a.bv >>> 64⟩ : U128) := rfl
    simp only [f,
      F192Unreduced.from_wide.closure.Insts.CoreOpsFunctionFnMutTupleU128ArrayU642.call_mut,
      lift, bind_ok, shift]
    rfl
  rw [F192Unreduced.from_wide, map3 f split64 h]
  exact Aeneas.Std.bind_ok _ _

theorem joined (x : BitVec 128) :
    (((x >>> 64).setWidth 64).setWidth 128 <<< 64) ||| (x.setWidth 64).setWidth 128 = x := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_or, BitVec.getLsbD_setWidth, BitVec.getLsbD_shiftLeft,
    BitVec.getLsbD_ushiftRight]
  by_cases h : i < 64
  · simp [hi,h]
  · simp [hi,h,show i-64<128 by omega,show i-64<64 by omega,show 64+(i-64)=i by omega]

theorem reduce_eq (x : U128) : field.gf2_64.reduce x = ok (RustField.reduced x) := by
  exact RustField.reduce_ok x

theorem clmul_eq (a b : U64) : verifier_field.clmul a b = ok (RustField.product a b) := by
  rw [← RustField.product_ok]
  unfold verifier_field.clmul RustField.field.clmul verifier_field.clmul_low RustField.field.clmul_low
  unfold verifier_field.clmul_low.M1 verifier_field.clmul_low.M2 verifier_field.clmul_low.M3
  unfold RustField.field.clmul_low.M1 RustField.field.clmul_low.M2 RustField.field.clmul_low.M3
  unfold verifier_field.clmul_low.M0 RustField.field.clmul_low.M0
  rfl

theorem reduce_map (a b c : U128) :
    F192Unreduced.reduce ⟨Std.Array.make 3#usize [split64 a, split64 b, split64 c]⟩ =
      ok ⟨RustField.reduced a,RustField.reduced b,RustField.reduced c⟩ := by
  let f := F192Unreduced.reduce.closure.Insts.CoreOpsFunctionFnMutTupleArrayU642U64
  have h (x : U128) : f.call_mut () (split64 x) = ok (RustField.reduced x, ()) := by
    have shift (a : U128) : a <<< 64#i32 = ok (⟨a.bv <<< 64⟩ : U128) := rfl
    simp only [f, F192Unreduced.reduce.closure.Insts.CoreOpsFunctionFnMutTupleArrayU642U64.call_mut,
      split64, lo, hi, lift, bind_ok, shift, reduce_eq]
    have recov : (⟨(((x.bv >>> 64).setWidth 64).setWidth 128 <<< 64) |||
        (x.bv.setWidth 64).setWidth 128⟩ : U128) = x := by rw [joined]
    exact congrArg (fun p => ok (RustField.reduced p, ())) recov
  have join : core.array.Array.map f (Std.Array.make 3#usize [split64 a,split64 b,split64 c]) () =
      ok (Std.Array.make 3#usize [RustField.reduced a,RustField.reduced b,RustField.reduced c]) := by
    have vals : (Std.Array.make 3#usize [split64 a,split64 b,split64 c]).val =
      [split64 a,split64 b,split64 c] := rfl
    simp only [core.array.Array.map, vals, applyAll, h, bind_ok]
    rfl
  unfold F192Unreduced.reduce
  unfold f at join
  simp only [join, bind_ok, i0, i1, i2]

theorem times_ok (a b : F192) : RustWide.mul a b = ok (ofE (times (toE a) (toE b))) := by
  simp only [RustWide.mul, F192.Insts.CoreOpsArithMulF192F192.mul, F192.mul_unreduced,
    software.mul_unreduced, F192.to_limbs, i0, i1, i2, clmul_eq,
    lift, bind_ok, split_map, reduce_map]
  have swap (x y z : U128) : (x ^^^ y ^^^ z) = (x ^^^ z ^^^ y) := by
    apply UScalar.eq_of_val_eq
    simp only [UScalar.val, UScalar.bv_xor, BitVec.toNat_xor]
    ac_rfl
  unfold times ofE toE
  rw [swap (_ ^^^ RustField.product a.c0 b.c0) (RustField.product a.c1 b.c1) (RustField.product a.c2 b.c2)]

theorem add_ok (a b : F192) : RustWide.add a b = ok (ofE (plus (toE a) (toE b))) := by
  simp only [RustWide.add, F192.Insts.CoreOpsArithAddF192F192.add, lift, bind_ok, ofE, plus, toE]

theorem add_correct (a b : F192) :
    ∃ r, RustWide.add a b = ok r ∧ scalar (toE r) = (scalar (toE a) ^^^ scalar (toE b)) :=
  ⟨_, add_ok a b, plus_eq _ _⟩

theorem mul_correct (a b : F192) :
    ∃ r, RustWide.mul a b = ok r ∧ scalar (toE r) = Algebra.mul (scalar (toE a)) (scalar (toE b)) :=
  ⟨_, times_ok a b, times_scalar _ _⟩
end
end RustWide
