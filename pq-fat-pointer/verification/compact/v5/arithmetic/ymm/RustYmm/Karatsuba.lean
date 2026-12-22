module
public import RustYmm.Funs
@[expose] public section
namespace RustYmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
set_option linter.internalConstructors false
noncomputable section
theorem i0 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 0#usize = ok a := rfl
theorem i1 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 1#usize = ok b := rfl
theorem i2 {T : Type} (a b c : T) :
    Std.Array.index_usize (Std.Array.make 3#usize [a,b,c]) 2#usize = ok c := rfl

theorem i20 {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 0#usize = ok a := rfl

theorem i21 {T : Type} (a b : T) :
    Std.Array.index_usize (Std.Array.make 2#usize [a,b]) 1#usize = ok b := rfl

theorem i40 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 0#usize = ok a := rfl

theorem i41 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 1#usize = ok b := rfl

theorem i42 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 2#usize = ok c := rfl

theorem i43 {T : Type} (a b c d : T) :
    Std.Array.index_usize (Std.Array.make 4#usize [a,b,c,d]) 3#usize = ok d := rfl


def pair (x y : U64) : __m256i := ⟨x,0#u64,y,0#u64⟩

theorem join_pair (x y : U64) :
    karatsuba_vec2.closure.Insts.CoreOpsFunctionFnTupleArrayU642__m256i.call ()
      (Std.Array.make 2#usize [x,y]) = ok (pair x y) := by
  simp only [karatsuba_vec2.closure.Insts.CoreOpsFunctionFnTupleArrayU642__m256i.call,
    i20, i21, lift, bind_ok, avx._mm256_set_epi64x]
  rfl

theorem xor_pair (x y z w : U64) :
    karatsuba_vec2.closure_8.Insts.CoreOpsFunctionFnPair__m256i__m256i__m256i.call ()
      (pair x y,pair z w) = ok (pair (x ^^^ z) (y ^^^ w)) := by
  have hz : (0#u64 : U64) ^^^ 0#u64 = 0#u64 := by decide +kernel
  change ok (⟨x ^^^ z, (0#u64 : U64) ^^^ 0#u64, y ^^^ w, (0#u64 : U64) ^^^ 0#u64⟩ : __m256i) = _
  rw [hz]
  rfl

theorem prod_pair (x y z w : U64) :
    karatsuba_vec2.closure_7.Insts.CoreOpsFunctionFnPair__m256i__m256i__m256i.call ()
      (pair x y,pair z w) = ok (pack (RustField.product x z) (RustField.product y w)) := by
  have ex (a b : U64) : prod a b = RustField.product a b := by
    rw [prod, ← product_eq]
  rw [← ex, ← ex]
  rfl

theorem xor_pack (x y z w : U128) :
    karatsuba_vec2.closure_8.Insts.CoreOpsFunctionFnPair__m256i__m256i__m256i.call ()
      (pack x y,pack z w) = ok (pack (x ^^^ z) (y ^^^ w)) := by
  simp only [karatsuba_vec2.closure_8.Insts.CoreOpsFunctionFnPair__m256i__m256i__m256i.call,
    avx2._mm256_xor_si256, pack, UScalar.bv_xor, BitVec.setWidth_xor, BitVec.ushiftRight_xor_distrib]
  rfl

theorem map2 {T U : Type} (f : Aeneas.Std.core.ops.function.FnMut Unit T U) (g : T → U)
    (h : ∀ x, f.call_mut () x = ok (g x, ())) (a b : T) :
    _root_.core.array.Array.map f (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [g a,g b]) := by
  have vals : (Std.Array.make 2#usize [a,b]).val = [a,b] := rfl
  simp only [_root_.core.array.Array.map, vals, RustWide.applyAll, h, bind_ok]
  rfl

theorem map_1 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_1.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c0,b.c0]) :=
  map2 karatsuba_vec2.closure_1.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c0 (fun _ => rfl) a b

theorem map_2 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_2.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c1,b.c1]) :=
  map2 karatsuba_vec2.closure_2.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c1 (fun _ => rfl) a b

theorem map_3 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_3.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c2,b.c2]) :=
  map2 karatsuba_vec2.closure_3.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c2 (fun _ => rfl) a b

theorem map_4 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_4.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c0,b.c0]) :=
  map2 karatsuba_vec2.closure_4.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c0 (fun _ => rfl) a b

theorem map_5 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_5.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c1,b.c1]) :=
  map2 karatsuba_vec2.closure_5.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c1 (fun _ => rfl) a b

theorem map_6 (a b : F192) :
    _root_.core.array.Array.map karatsuba_vec2.closure_6.Insts.CoreOpsFunctionFnMutTupleF192U64
      (Std.Array.make 2#usize [a,b]) () =
    ok (Std.Array.make 2#usize [a.c2,b.c2]) :=
  map2 karatsuba_vec2.closure_6.Insts.CoreOpsFunctionFnMutTupleF192U64 F192.c2 (fun _ => rfl) a b

def wide (a b : F192) : U128 × U128 × U128 :=
  let p0 := RustField.product a.c0 b.c0
  let p1 := RustField.product a.c1 b.c1
  let p2 := RustField.product a.c2 b.c2
  let p01 := RustField.product (a.c0 ^^^ a.c1) (b.c0 ^^^ b.c1)
  let p02 := RustField.product (a.c0 ^^^ a.c2) (b.c0 ^^^ b.c2)
  let p12 := RustField.product (a.c1 ^^^ a.c2) (b.c1 ^^^ b.c2)
  let q := p0 ^^^ p12
  (q ^^^ p1 ^^^ p2, q ^^^ p01, p0 ^^^ p1 ^^^ p02)

theorem karatsuba_eq (a b x y : F192) :
    karatsuba_vec2 (Std.Array.make 2#usize [a,b]) (Std.Array.make 2#usize [x,y]) =
    ok (Std.Array.make 3#usize
      [pack (wide a x).1 (wide b y).1,
       pack (wide a x).2.1 (wide b y).2.1,
       pack (wide a x).2.2 (wide b y).2.2]) := by
  simp only [karatsuba_vec2, map_1, map_2, map_3, map_4, map_5, map_6,
    bind_ok, join_pair, prod_pair, xor_pair, x86_64.fold,
    xor_pack, wide]
