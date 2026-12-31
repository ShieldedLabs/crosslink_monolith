module
public import RustXmm.Funs
@[expose] public section
namespace RustXmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.RustXmm.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
noncomputable section

theorem loop_eq (t : Std.Array U8 32#usize) (i : Std.Usize) :
    G_SPILL_256_loop t i = RustYmm.field.gf2_64x3.x86_64.G_SPILL_256_loop t i := by
  rw [G_SPILL_256_loop, RustYmm.field.gf2_64x3.x86_64.G_SPILL_256_loop]
  by_cases h : i < 32#usize
  · have hmax : i.val + (1#usize : Std.Usize).val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨j,hj,hval⟩ := RustYmm.of_spec (UScalar.add_spec hmax)
    have ih (u : Std.Array U8 32#usize) := loop_eq u j
    simp only [ite_eq_left h,hj,bind_ok,ih]
  · simp only [ite_eq_right h]
termination_by 32 - i.val
decreasing_by
  change i.val < 32 at h
  change j.val = i.val + 1 at hval
  omega

theorem table_eq : G_SPILL_256 = ok (RustYmm.state 32) := by
  rw [← RustYmm.table_eq]
  unfold G_SPILL_256 RustYmm.field.gf2_64x3.x86_64.G_SPILL_256
  exact loop_eq ..

theorem bits_eq (p q : Plain W) (a : W) : bits p q a = ok a := by
  simp [bits, core.mem.size_of, core.mem.transmute_copy, bind_ok, massert]

theorem reg_pair (x y : U64) : reg (pair64 x y) = (x,y) := rfl

theorem prod_lo (a b : W) : pclmulqdq._mm_clmulepi64_si128 0#i32 a b =
    ok (pack (RustField.product (reg a).1 (reg b).1)) := by
  unfold pack
  rw [product_eq]
  rfl

theorem prod_hi (a b : W) : pclmulqdq._mm_clmulepi64_si128 17#i32 a b =
    ok (pack (RustField.product (reg a).2 (reg b).2)) := by
  unfold pack
  rw [product_eq]
  rfl

theorem xor_pack (x y : U128) :
    karatsuba.closure.Insts.CoreOpsFunctionFnPair__m128i__m128i__m128i.call ()
      (pack x,pack y) = ok (pack (x ^^^ y)) := by
  change sse2._mm_xor_si128 (pack x) (pack y) = _
  simp only [sse2._mm_xor_si128, pack, reg_pair, UScalar.bv_xor, BitVec.setWidth_xor,
    BitVec.ushiftRight_xor_distrib]
  rfl

def toY (a : F192) : RustYmm.field.gf2_64x3.F192 := ⟨a.c0,a.c1,a.c2⟩

theorem pair_eq (x y : U64) : pair x y = ok (pair64 x y) := by
  unfold pair
  exact bits_eq ..

theorem karatsuba_eq (a b : F192) :
    karatsuba a b = ok (Std.Array.make 3#usize
      [pack (RustYmm.wide (toY a) (toY b)).1, pack (RustYmm.wide (toY a) (toY b)).2.1,
       pack (RustYmm.wide (toY a) (toY b)).2.2]) := by
  simp only [karatsuba, pair_eq, sse2._mm_unpacklo_epi64, sse2._mm_xor_si128, reg_pair, prod_lo,
    prod_hi, lift, bind_ok, x86_64.fold, xor_pack, RustYmm.wide, toY]
