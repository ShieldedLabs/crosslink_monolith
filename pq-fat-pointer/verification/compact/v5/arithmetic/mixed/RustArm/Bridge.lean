module
public import RustArm.Funs
public import RustMixed.Bridge
@[expose] public section
namespace RustArm
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
open field.gf2_64x3 field.gf2_64x3.aarch64
open _root_.core.core_arch.arm_shared.neon
open _root_.core.core_arch.arm_shared.neon.generated
open _root_.core.core_arch.aarch64.neon.generated
open RustNeon (pair laneReduce reduced_eq)
noncomputable section

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩
def fromE (a : E) : F192 := ⟨a.c0,a.c1,a.c2⟩
def toN (a : F192) : RustNeon.field.gf2_64x3.F192 := ⟨a.c0,a.c1,a.c2⟩
def mac (a b : F192) := RustNeon.wide (toN a) (toN b)
def reg (a : W) : Pair := (a.val[0]?.getD 0#u64,a.val[1]?.getD 0#u64)
def words (a : Pair) : W := Std.Array.make 2#usize [a.1,a.2]

theorem lane_eq (a : Pair) :
    reduce_lane a (27#u64,27#u64) = ok (laneReduce a) :=
  RustNeon.lane_eq a

theorem reduce3_eq (x y z : U128) :
    reduce3 (Std.Array.make 3#usize [pair x,pair y,pair z]) =
    ok ⟨RustField.reduced x,RustField.reduced y,RustField.reduced z⟩ := by
  have first (a : uint64x2_t) : vgetq_lane_u64 0#i32 a = ok a.1 := rfl
  have second (a : uint64x2_t) : vgetq_lane_u64 1#i32 a = ok a.2 := rfl
  simp only [reduce3, RustYmm.i0, RustYmm.i1, RustYmm.i2, bind_ok, vdupq_n_u64, field.gf2_64.R64,
    lane_eq, aarch64.join, vzip1q_u64, first, second, reduced_eq, F192.new]

theorem reduce_ok (u : Deferred.Acc) :
    RustArm.reduce ⟨RustMixed.coeffs u⟩ = ok (fromE (Deferred.finish u)) := by
  have map := RustWide.map3
    aarch64.reduce.closure.Insts.CoreOpsFunctionFnMutTupleArrayU642uint64x2_t reg (fun _ => Aeneas.Std.bind_ok _ _)
  have unpack (x : U128) : reg (RustXmm.pack x) = pair x := rfl
  simp only [RustArm.reduce,F192Unreduced.reduce,aarch64.reduce,RustMixed.coeffs,
    map,unpack,bind_ok,reduce3_eq,fromE,Deferred.finish]

theorem unreduced_eq (x y z : U128) :
    unreduced (Std.Array.make 3#usize [pair x,pair y,pair z]) =
    ok ⟨RustMixed.coeffs (x,y,z)⟩ := by
  have map := RustWide.map3
    unreduced.closure.Insts.CoreOpsFunctionFnMutTupleuint64x2_tArrayU642 words (fun _ => Aeneas.Std.bind_ok _ _)
  simp only [unreduced, map, bind_ok]
  rfl

theorem mixed_ok (a : F192) (k : U64) :
    mixed a k = ok ⟨RustMixed.coeffs (Deferred.byBase (toE a) k)⟩ := by
  have hi_eq (x y : Pair) : hi x y = ok (pair (RustField.product x.2 y.2)) := RustNeon.hi_eq x y
  have lo_eq (x y : Pair) : lo x y = ok (pair (RustField.product x.1 y.1)) := RustNeon.lo_eq x y
  simp only [mixed, F192.mul_base_unreduced, aarch64.mul_base_unreduced, mul_base_lanes,
    aarch64.split, vcreate_u64, vcombine_u64, vdupq_n_u64, bind_ok, lo_eq, hi_eq,
    Deferred.byBase, toE]
  exact (Aeneas.Std.bind_ok _ _).trans (unreduced_eq _ _ _)

theorem schoolbook_eq (a b : F192) :
    schoolbook a b = ok (Std.Array.make 3#usize
      [pair (mac a b).1,pair (mac a b).2.1,pair (mac a b).2.2]) :=
  RustNeon.schoolbook_eq (toN a) (toN b)

theorem wide_ok (a b : F192) :
    wide a b = ok ⟨RustMixed.coeffs (mac a b)⟩ := by
  simp only [wide, F192.mul_unreduced, aarch64.mul_unreduced, schoolbook_eq, bind_ok, unreduced_eq]

theorem mixed_correct (a : F192) (k : U64) :
    ∃ u r, mixed a k = ok u ∧ RustArm.reduce u = ok r ∧
      scalar (toE r) = Algebra.mul (scalar (toE a)) k.val :=
  ⟨_,_,mixed_ok a k, reduce_ok _, Deferred.byBase_eq (toE a) k⟩

theorem dot_correct (xs ys : List F192) :
    scalar (Deferred.finish ((List.zipWith mac xs ys).foldl Deferred.merge Deferred.zero)) =
    Algebra.dot (xs.map (scalar ∘ toE)) (ys.map (scalar ∘ toE)) :=
  Deferred.dot_eq toE mac (fun a b => RustNeon.result_eq (toN a) (toN b)) xs ys
end
end RustArm
