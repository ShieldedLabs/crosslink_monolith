module
public import RustYmm.Karatsuba
public import RustYmm.Reduce
@[expose] public section
namespace RustYmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
set_option linter.internalConstructors false
noncomputable section

theorem bits_eq (a : __m256i) :
    bits core.core_arch.x86.__m256i.Insts.Rust_ymmPlain
      (Array.Insts.Rust_ymmPlain 4#usize U64.Insts.Rust_ymmPlain) a =
    ok (words a) := by
  simp [bits, core.mem.size_of, core.mem.transmute_copy, bind_ok, massert]

theorem from2 {T F : Type} (f : Aeneas.Std.core.ops.function.FnMut F Std.Usize T)
    (z : F) (a b : T) (h0 : f.call_mut z 0#usize = ok (a,z))
    (h1 : f.call_mut z 1#usize = ok (b,z)) :
    Aeneas.Std.core.array.from_fn 2#usize f z = ok (Std.Array.make 2#usize [a,b]) := by
  have h := Aeneas.Std.core.array.from_fn.spec 2#usize f z (fun _ g => g = z)
    (fun i v => v = if i = 0 then a else b) rfl
  have calls : ∀ (i : Std.Usize) (g : F), i.val < (2#usize : Std.Usize).val → g = z →
      WP.spec (f.call_mut g i) (fun p => p.1 = (if i.val = 0 then a else b) ∧ p.2 = z) := by
    intro i g hi hgz
    subst g
    change i.val < 2 at hi
    by_cases he : i.val = 0
    · have hz : i = 0#usize := UScalar.eq_of_val_eq he
      rw [hz,h0,WP.spec_ok]
      exact ⟨rfl,rfl⟩
    · have hz : i = 1#usize := UScalar.eq_of_val_eq (show i.val = 1 by omega)
      rw [hz,h1,WP.spec_ok]
      exact ⟨rfl,rfl⟩
  obtain ⟨out,hout,hpost⟩ := of_spec (h calls)
  rw [hout]
  apply congrArg Result.ok
  apply Std.Array.ext
  have hlen : out.val.length = 2 := out.property
  have eq : (Std.Array.make 2#usize [a,b]).val = [a,b] := rfl
  rw [eq]
  apply List.ext_getElem hlen
  intro i hi _
  rw [hpost i hi]
  rw [hlen] at hi
  interval_cases i <;> rfl

theorem join_eq (a b : __m256i) :
    Aeneas.Std.core.array.from_fn 2#usize
      mul_vec2.closure.Insts.CoreOpsFunctionFnMutTupleUsizeF192 (words a, words b) =
    ok (Std.Array.make 2#usize [⟨a.w0,a.w1,b.w0⟩,⟨a.w2,a.w3,b.w2⟩]) := by
  have mul (x y : Std.Usize) (hx : x.val < 2) (hy : y.val = 2*x.val) : 2#usize * x = ok y := by
    have bound : (2#usize : Std.Usize).val * x.val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨z,hz,hval⟩ := of_spec (UScalar.mul_spec bound)
    rw [hz,UScalar.eq_of_val_eq (hval.trans hy.symm)]
  have add (x y : Std.Usize) (hx : x.val < 3) (hy : y.val = x.val + 1) : x + 1#usize = ok y := by
    have bound : x.val + (1#usize : Std.Usize).val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨z,hz,hval⟩ := of_spec (UScalar.add_spec bound)
    rw [hz,UScalar.eq_of_val_eq (hval.trans hy.symm)]
  apply from2 <;> simp only [
    mul_vec2.closure.Insts.CoreOpsFunctionFnMutTupleUsizeF192.call_mut,
    mul 0#usize 0#usize (by decide) rfl,mul 1#usize 2#usize (by decide) rfl,
    add 0#usize 1#usize (by decide) rfl,add 2#usize 3#usize (by decide) rfl,
    bind_ok, F192.new]
  · change (do
      let x ← Std.Array.index_usize (words a) 0#usize
      let y ← Std.Array.index_usize (words a) 1#usize
      let z ← Std.Array.index_usize (words b) 0#usize
      ok ((⟨x,y,z⟩ : F192), words a, words b)) = _
    simp only [words, i40, i41, bind_tc_eq, bind_ok]
    rfl
  · change (do
      let x ← Std.Array.index_usize (words a) 2#usize
      let y ← Std.Array.index_usize (words a) 3#usize
      let z ← Std.Array.index_usize (words b) 2#usize
      ok ((⟨x,y,z⟩ : F192), words a, words b)) = _
    simp only [words, i42, i43, bind_tc_eq, bind_ok]
    rfl

def result (a b : F192) : F192 :=
  ⟨RustField.reduced (wide a b).1, RustField.reduced (wide a b).2.1,
   RustField.reduced (wide a b).2.2⟩

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩

theorem fold0 (p q u v : Nat) : (p ^^^ q ^^^ u ^^^ v) = (p ^^^ (q ^^^ u ^^^ v)) := by ac_rfl
theorem fold1 (p q r x y : Nat) : (p ^^^ y ^^^ x) =
    (x ^^^ p ^^^ q ^^^ (y ^^^ q ^^^ r) ^^^ r) := by
  calc
    _ = p ^^^ y ^^^ x ^^^ (q ^^^ q) ^^^ (r ^^^ r) := by simp
    _ = _ := by ac_rfl
theorem fold2 (p q r x : Nat) : (p ^^^ q ^^^ x) = (x ^^^ p ^^^ r ^^^ q ^^^ r) := by
  calc
    _ = p ^^^ q ^^^ x ^^^ (r ^^^ r) := by simp
    _ = _ := by ac_rfl

theorem result_times (a b : F192) : toE (result a b) = times (toE a) (toE b) := by
  have h (x y : E) (h0 : x.c0.val = y.c0.val) (h1 : x.c1.val = y.c1.val)
      (h2 : x.c2.val = y.c2.val) : x = y := by
    cases x
    cases y
    exact RustField.field.E.mk.injEq .. |>.mpr
      ⟨UScalar.eq_of_val_eq h0, UScalar.eq_of_val_eq h1, UScalar.eq_of_val_eq h2⟩
  apply h <;> simp only [toE, result, times, wide, RustField.reduced_xor, val_xor]
  · exact fold0 ..
  · exact fold1 ..
  · exact fold2 ..

theorem result_eq (a b : F192) :
    scalar (toE (result a b)) = FlatProtocol.Algebra.mul (scalar (toE a)) (scalar (toE b)) := by
  rw [result_times, times_scalar]

theorem mul2_correct (a b x y : F192) :
    mul2 (Std.Array.make 2#usize [a,b]) (Std.Array.make 2#usize [x,y]) =
    ok (Std.Array.make 2#usize [result a x,result b y]) := by
  simp only [mul2, mul_vec2, karatsuba_eq, i0, i1, i2, bind_ok, bits_eq, join_eq,
    reduce_halves256, avx2._mm256_unpackhi_epi64, avx2._mm256_unpacklo_epi64,
    reduce_lanes, pack, reduce_words, result]
theorem mul4_correct (a0 a1 a2 a3 b0 b1 b2 b3 : F192) :
    mul4 (Std.Array.make 4#usize [a0,a1,a2,a3])
      (Std.Array.make 4#usize [b0,b1,b2,b3]) =
      ok (Std.Array.make 4#usize [result a0 b0,result a1 b1,result a2 b2,result a3 b3]) := by
  simp only [mul4, i40, i41, i42, i43, bind_ok, mul2_correct, i20, i21]
end
end RustYmm
