module
public import RustNeon.Reduction
@[expose] public section
namespace RustNeon
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
open _root_.core.core_arch.arm_shared.neon
open _root_.core.core_arch.arm_shared.neon.generated
open _root_.core.core_arch.aarch64.neon.generated
open field.gf2_64x3 field.gf2_64x3.aarch64
noncomputable section

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩

private theorem xor_pair (x y : U128) :
    aarch64.xor (pair x) (pair y) = ok (pair (x ^^^ y)) := by
  simp only [aarch64.xor, veorq_u64, pair, UScalar.bv_xor, BitVec.setWidth_xor,
    BitVec.ushiftRight_xor_distrib]
  rfl

private theorem xor3_pair (x y z : U128) :
    xor3 (pair x) (pair y) (pair z) = ok (pair (x ^^^ y ^^^ z)) := by
  simp only [xor3, field.neon.xor3_u64, veor3q_u64, pair, UScalar.bv_xor, BitVec.setWidth_xor,
    BitVec.ushiftRight_xor_distrib]
  rfl

private theorem i0 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 0#usize = ok a := rfl
private theorem i1 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 1#usize = ok b := rfl
private theorem i2 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 2#usize = ok c := rfl

theorem reduce3_eq (x y z : U128) :
    reduce3 (Std.Array.make 3#usize [pair x,pair y,pair z]) =
    ok ⟨RustField.reduced x,RustField.reduced y,RustField.reduced z⟩ := by
  have first (a : uint64x2_t) : vgetq_lane_u64 0#i32 a = ok a.1 := rfl
  have second (a : uint64x2_t) : vgetq_lane_u64 1#i32 a = ok a.2 := rfl
  simp only [reduce3, i0, i1, i2, bind_ok, vdupq_n_u64, field.gf2_64.R64, lane_eq,
    aarch64.join, vzip1q_u64, first, second, reduced_eq, F192.new]

def wide (a b : F192) : U128 × U128 × U128 :=
  let c3 := RustField.product a.c1 b.c2 ^^^ RustField.product a.c2 b.c1
  let c4 := RustField.product a.c2 b.c2
  (RustField.product a.c0 b.c0 ^^^ c3,
   RustField.product a.c0 b.c1 ^^^ RustField.product a.c1 b.c0 ^^^ (c3 ^^^ c4),
   RustField.product a.c0 b.c2 ^^^ RustField.product a.c1 b.c1 ^^^ (RustField.product a.c2 b.c0 ^^^ c4))

theorem schoolbook_eq (a b : F192) :
    schoolbook a b = ok (Std.Array.make 3#usize
      [pair (wide a b).1,pair (wide a b).2.1,pair (wide a b).2.2]) := by
  have ext (x y : uint64x2_t) : vextq_u64 1#i32 x y = ok (x.2,y.1) := rfl
  simp only [schoolbook, aarch64.split, vcreate_u64, vcombine_u64, vdupq_n_u64, bind_ok, ext,
    lo_eq, hi_eq, xor_pair, xor3_pair, wide]
  rfl

def result (a b : F192) : F192 :=
  ⟨RustField.reduced (wide a b).1, RustField.reduced (wide a b).2.1,
   RustField.reduced (wide a b).2.2⟩

theorem mul_eq (a b : F192) :
    F192.Insts.CoreOpsArithMulF192F192.mul a b = ok (result a b) := by
  simp only [F192.Insts.CoreOpsArithMulF192F192.mul, aarch64.mul, schoolbook_eq, bind_ok,
    reduce3_eq, result]

theorem result_eq (a b : F192) :
    scalar (toE (result a b)) = Algebra.mul (scalar (toE a)) (scalar (toE b)) := by
  have h := base_correct
  unfold BaseCorrect at h
  simp only [Algebra.mul, limb0, limb1, limb2]
  simp only [scalar, toE, result, wide, RustField.reduced_xor, val_xor, h, Nat.xor_assoc]

theorem mul_correct (a b : F192) :
    ∃ r, RustNeon.mul a b = ok r ∧ scalar (toE r) = Algebra.mul (scalar (toE a)) (scalar (toE b)) :=
  ⟨_, mul_eq _ _, result_eq _ _⟩

private theorem i20 {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 0#usize = ok a := rfl

private theorem i21 {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 1#usize = ok b := rfl

theorem mul2_correct (a0 a1 b0 b1 : F192) :
    mul2 (Std.Array.make 2#usize [a0,a1])
      (Std.Array.make 2#usize [b0,b1]) =
      ok (Std.Array.make 2#usize [result a0 b0,result a1 b1]) := by
  simp only [mul2, i20, i21, bind_ok, mul_eq]

private theorem i40 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 0#usize = ok a := rfl

private theorem i41 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 1#usize = ok b := rfl

private theorem i42 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 2#usize = ok c := rfl

private theorem i43 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 3#usize = ok d := rfl

theorem mul4_correct (a0 a1 a2 a3 b0 b1 b2 b3 : F192) :
    mul4 (Std.Array.make 4#usize [a0,a1,a2,a3])
      (Std.Array.make 4#usize [b0,b1,b2,b3]) =
      ok (Std.Array.make 4#usize [result a0 b0,result a1 b1,result a2 b2,result a3 b3]) := by
  simp only [mul4, i40, i41, i42, i43, bind_ok, mul2_correct, i20, i21]
end
end RustNeon
