module
public import RustMixed.Funs
public import RustMixed.Accum
@[expose] public section
namespace RustMixed
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
open field.gf2_64x3 field.gf2_64x3.x86_64
open RustXmm (W pair64 pack reg)
noncomputable section

theorem bits_eq (p q : Plain W) (a : W) : bits p q a = ok a := by
  simp [bits, core.mem.size_of, core.mem.transmute_copy, RustXmm.core.mem.size_of,
    RustXmm.core.mem.transmute_copy, bind_ok, massert]

theorem map_eq (p q : Plain W) (a b c : W) :
    _root_.core.array.Array.map (P.Insts.CoreOpsFunctionFnMutTupleVW p q)
      (Std.Array.make 3#usize [a,b,c]) (bits p q) = ok (Std.Array.make 3#usize [a,b,c]) := by
  have vals : (Std.Array.make 3#usize [a,b,c]).val = [a,b,c] := rfl
  simp only [_root_.core.array.Array.map, vals, RustWide.applyAll,
    P.Insts.CoreOpsFunctionFnMutTupleVW.call_mut, bits_eq, bind_ok]
  rfl

theorem prod_mixed (a b : W) :
    RustXmm.core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128 1#i32 a b =
    ok (pack (RustField.product (reg a).2 (reg b).1)) := by
  unfold pack
  rw [product_eq]
  rfl

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩
def coeffs (u : Deferred.Acc) : Std.Array W 3#usize :=
  Std.Array.make 3#usize [pack u.1,pack u.2.1,pack u.2.2]

theorem mixed_ok (a : F192) (k : U64) :
    mixed a k = ok ⟨coeffs (Deferred.byBase (toE a) k)⟩ := by
  have pair_eq (x y : U64) : pair x y = ok (pair64 x y) := by
    unfold pair
    exact bits_eq ..
  have cvt (x : U64) :
      core.core_arch.x86_64.sse2._mm_cvtsi64_si128 (UScalar.hcast .I64 x) = ok (pair64 x 0#u64) := rfl
  simp only [mixed, F192.mul_base_unreduced, x86_64.mul_base_unreduced, pair_eq, lift, bind_ok,
    cvt, core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128, RustXmm.prod_lo, prod_mixed,
    RustXmm.reg_pair, map_eq, coeffs, Deferred.byBase, toE]

abbrev X := RustXmm.field.gf2_64x3.F192
def toX (a : E) : X := ⟨a.c0,a.c1,a.c2⟩

theorem reduce_ok (u : Deferred.Acc) :
    RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨coeffs u⟩ = ok (toX (Deferred.finish u)) := by
  have lo (x y : U64) : Std.Array.index_usize (pair64 x y) 0#usize = ok x := rfl
  have hi (x y : U64) : Std.Array.index_usize (pair64 x y) 1#usize = ok y := rfl
  have cast_ok (x : U64) : IScalar.hcast .U64 (⟨x.bv⟩ : I64) = x := by
    apply UScalar.eq_of_val_eq
    apply congrArg BitVec.toNat
    rw [IScalar.hcast_bv_eq]
    change x.bv.signExtend 64 = x.bv
    simp
  simp only [RustXmm.field.gf2_64x3.F192Unreduced.reduce,
    RustXmm.field.gf2_64x3.x86_64.reduce, coeffs, RustXmm.map_eq, bind_ok,
    RustYmm.i0, RustYmm.i1, RustYmm.i2, RustXmm.core.core_arch.x86.sse2._mm_unpacklo_epi64,
    RustXmm.core.core_arch.x86.sse2._mm_unpackhi_epi64, RustXmm.reduce_lanes, pack,
    RustXmm.reg_pair, RustYmm.reduce_words, RustXmm.bits_eq, lo, hi,
    RustXmm.core.core_arch.x86_64.sse2._mm_cvtsi128_si64, lift, cast_ok, toX, Deferred.finish]

def wide (a b : X) : Deferred.Acc := RustYmm.wide (RustXmm.toY a) (RustXmm.toY b)

theorem wide_ok (a b : X) :
    RustXmm.field.gf2_64x3.F192.mul_unreduced a b = ok ⟨coeffs (wide a b)⟩ := by
  simp only [RustXmm.field.gf2_64x3.F192.mul_unreduced, RustXmm.field.gf2_64x3.x86_64.mul_unreduced,
    RustXmm.karatsuba_eq, RustXmm.map_eq, bind_ok, coeffs, wide]

theorem mixed_correct (a : F192) (k : U64) :
    ∃ u r, mixed a k = ok u ∧
      RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨u.coeffs⟩ = ok r ∧
      scalar (RustXmm.toE r) = Algebra.mul (scalar (toE a)) k.val :=
  ⟨_,_,mixed_ok a k, reduce_ok _, Deferred.byBase_eq (toE a) k⟩

theorem dot_correct (xs ys : List X) :
    scalar (Deferred.finish ((List.zipWith wide xs ys).foldl Deferred.merge Deferred.zero)) =
    Algebra.dot (xs.map (scalar ∘ RustXmm.toE)) (ys.map (scalar ∘ RustXmm.toE)) :=
  Deferred.dot_eq RustXmm.toE wide
    (fun a b => RustYmm.result_eq (RustXmm.toY a) (RustXmm.toY b)) xs ys
end
end RustMixed
