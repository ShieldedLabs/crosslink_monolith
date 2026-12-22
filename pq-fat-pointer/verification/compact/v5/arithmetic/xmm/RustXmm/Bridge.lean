module
public import RustXmm.Karatsuba
@[expose] public section
namespace RustXmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.RustXmm.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
noncomputable section

open RustYmm (table nibble nibble_bound low spill red)

theorem byte_eq (x : U64) :
    RustYmm.byte (table.take 16) 0 (nibble x) = (⟨low (spill x.bv)⟩ : U64) := by
  rw [← RustYmm.byte_eq x 0 (by decide)]
  unfold RustYmm.byte
  rw [List.getElem?_take_of_lt (by simpa using nibble_bound x)]

theorem shuffle_eq (x y : U64) :
    ssse3._mm_shuffle_epi8 (table.take 16) (pair64 (nibble x) (nibble y)) =
    ok (pair64 ⟨low (spill x.bv)⟩ ⟨low (spill y.bv)⟩) := by
  have h0 : (table.take 16)[0]? = some 0#u8 := by decide +kernel
  simp only [ssse3._mm_shuffle_epi8, reg_pair, h0, nibble_bound, and_self, ite_true, byte_eq]

theorem reduce_lanes (l h : W) : reduce_lanes128 l h =
    ok (pair64 (red (reg l).1 (reg h).1) (red (reg l).2 (reg h).2)) := by
  have tab : (Std.Array.to_slice (RustYmm.state 32)).val = table := by
    change (RustYmm.state 32).val = table
    rw [RustYmm.state_val]
    simp [List.take_of_length_le (by simp [table] : table.length ≤ 32)]
  have load : sse2._mm_loadu_si128 table = ok (table.take 16) :=
    by simp [sse2._mm_loadu_si128, table]
  have shift (x : W) : sse2._mm_srli_epi64 60#i32 x =
      ok (pair64 (nibble (reg x).1) (nibble (reg x).2)) := rfl
  simp only [reduce_lanes128, table_eq, lift, bind_ok, core.slice.Slice.as_ptr,
    core.ptr.const_ptr.RawPtrConstT.cast, tab, load, shift, shuffle_eq,
    sse2._mm_slli_epi64, sse2._mm_xor_si128, UScalar.bv_xor, reg_pair,
    show (1#i32 : I32).bv.toNat = 1 by rfl, show (3#i32 : I32).bv.toNat = 3 by rfl]
  apply congrArg Result.ok
  exact congr (congrArg pair64 (RustYmm.red_eq _ _)) (RustYmm.red_eq _ _)

theorem map_eq (p q : Plain W) (a b c : W) :
    _root_.core.array.Array.map (P.Insts.CoreOpsFunctionFnMutTupleVW p q)
      (Std.Array.make 3#usize [a,b,c]) (bits p q) = ok (Std.Array.make 3#usize [a,b,c]) := by
  have vals : (Std.Array.make 3#usize [a,b,c]).val = [a,b,c] := rfl
  simp only [_root_.core.array.Array.map, vals, RustWide.applyAll,
    P.Insts.CoreOpsFunctionFnMutTupleVW.call_mut, bits_eq, bind_ok]
  rfl

def fromY (a : RustYmm.field.gf2_64x3.F192) : F192 := ⟨a.c0,a.c1,a.c2⟩

theorem mul_ok (a b : F192) :
    RustXmm.mul a b = ok (fromY (RustYmm.result (toY a) (toY b))) := by
  have lo (x y : U64) : Std.Array.index_usize (pair64 x y) 0#usize = ok x := rfl
  have hi (x y : U64) : Std.Array.index_usize (pair64 x y) 1#usize = ok y := rfl
  simp only [RustXmm.mul, F192.Insts.CoreOpsArithMulF192F192.mul,
    F192.mul_unreduced, x86_64.mul_unreduced, karatsuba_eq, map_eq, bind_ok,
    F192Unreduced.reduce, x86_64.reduce, RustYmm.i0, RustYmm.i1, RustYmm.i2,
    sse2._mm_unpacklo_epi64, sse2._mm_unpackhi_epi64, reduce_lanes, pack,
    reg_pair, RustYmm.reduce_words, bits_eq, lo, hi, core.core_arch.x86_64.sse2._mm_cvtsi128_si64,
    lift, fromY, RustYmm.result]
  have cast_ok (x : U64) : IScalar.hcast .U64 (⟨x.bv⟩ : I64) = x := by
    apply UScalar.eq_of_val_eq
    apply congrArg BitVec.toNat
    rw [IScalar.hcast_bv_eq]
    change x.bv.signExtend 64 = x.bv
    simp
  rw [cast_ok]

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩
theorem mul_correct (a b : F192) :
    ∃ r, RustXmm.mul a b = ok r ∧
      scalar (toE r) = FlatProtocol.Algebra.mul (scalar (toE a)) (scalar (toE b)) :=
  ⟨_, mul_ok _ _, RustYmm.result_eq (toY a) (toY b)⟩
end
end RustXmm
