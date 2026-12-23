module
import all Aeneas.Std.Core.Cmp
public import GkrControl.Funs

/-! The two fixed-size array maps, the two vector maps, and the native Horner order. -/
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result alloc.vec FlatProtocol
open Compact.Portable
open RustReduction (value)
noncomputable section
set_option maxHeartbeats 1400000
set_option maxRecDepth 2400

theorem apply_word (a : ReaderNonce.E) :
    P.Insts.CoreOpsFunctionFnMutTupleEF192.call_mut from_scalar (scalarWords a) =
      ok (RustStackTape.word a,from_scalar) := by
  simp only [P.Insts.CoreOpsFunctionFnMutTupleEF192.call_mut,from_scalar,ops.F192.new,bind_ok]
  rfl

theorem fixed3 (a b c : ReaderNonce.E) :
    core.array.Array.map P.Insts.CoreOpsFunctionFnMutTupleEF192
        (Array.make 3#usize [scalarWords a,scalarWords b,scalarWords c]) from_scalar =
      ok (Array.make 3#usize [RustStackTape.word a,RustStackTape.word b,RustStackTape.word c]) := by
  have vals : (Array.make 3#usize [scalarWords a,scalarWords b,scalarWords c]).val = [scalarWords a,scalarWords b,scalarWords c] := rfl
  simp only [core.array.Array.map,vals,RustWide.applyAll,apply_word,bind_ok]
  rfl

theorem fixed2 (a b : ReaderNonce.E) :
    core.array.Array.map P.Insts.CoreOpsFunctionFnMutTupleEF192
        (Array.make 2#usize [scalarWords a,scalarWords b]) from_scalar =
      ok (Array.make 2#usize [RustStackTape.word a,RustStackTape.word b]) := by
  have vals : (Array.make 2#usize [scalarWords a,scalarWords b]).val = [scalarWords a,scalarWords b] := rfl
  simp only [core.array.Array.map,vals,RustWide.applyAll,apply_word,bind_ok]
  rfl

theorem ix0 (a b c : ops.F192) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 0#usize = ok a := rfl
theorem ix1 (a b c : ops.F192) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 1#usize = ok b := rfl
theorem ix2 (a b c : ops.F192) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 2#usize = ok c := rfl
theorem lo (a b : ops.F192) :
    Array.index_usize (Array.make 2#usize [a,b]) 0#usize = ok a := rfl
theorem hi (a b : ops.F192) :
    Array.index_usize (Array.make 2#usize [a,b]) 1#usize = ok b := rfl

theorem convert (x : ops.E) : from_scalar x = ok (expand x) := rfl
theorem single (x : ReaderNonce.E) : from_scalar (scalarWords x) = ok (RustStackTape.word x) := rfl

def castVec (xs : Vec ReaderNonce.E) := vectorMap expand (vectorMap scalarWords xs)

theorem convert_all (xs : Vec ReaderNonce.E) :
    ops.converted (vectorMap scalarWords xs) = ok (castVec xs) := rfl

/-- In the two lowered collect calls, retain every converted item, even
    when inputs repeat. The list operation invokes the projected converter. -/
theorem iterator (xs : Vec ops.E) :
    ∃ ys, ops.converted xs = ok ys ∧ ys.val.length = xs.val.length ∧
      xs.val.mapM from_scalar = ok ys.val := by
  refine ⟨vectorMap expand xs,rfl,?_,?_⟩
  · rw [vectorMap,Vec.from_val,List.length_map]
  · rw [vectorMap,Vec.from_val]
    generalize xs.val = ys
    induction ys with
    | nil => rfl
    | cons x xs ih =>
      simp only [List.mapM_cons,List.map_cons,convert,ih,bind_tc_ok]
      rfl

theorem cast_values (xs : Vec ReaderNonce.E) :
    (castVec xs).val.map value = xs.val.map ReaderNonce.scalar := by
  simp only [castVec,vectorMap,Vec.from_val,List.map_map,Function.comp_def]
  exact congrArg (fun f => xs.val.map f) (funext RustStackTape.word_value)

def times (x y : ops.F192) :=
  RustWide.ofE (ScalarBridge.times (RustWide.toE x) (RustWide.toE y))

def plus (x y : ops.F192) :=
  RustWide.ofE (ScalarBridge.plus (RustWide.toE x) (RustWide.toE y))

theorem multiply (x y : ops.F192) :
    ops.F192.Insts.CoreOpsArithMulF192F192.mul x y = ok (times x y) := RustWide.times_ok x y

theorem add (x y : ops.F192) :
    ops.F192.Insts.CoreOpsArithAddF192F192.add x y = ok (plus x y) := RustWide.add_ok x y

theorem times_value (x y : ops.F192) :
    value (times x y) = Algebra.mul (value x) (value y) := by
  simp only [times,value,RustGkrLayer.canonical,ScalarBridge.times_scalar]

theorem plus_value (x y : ops.F192) :
    value (plus x y) = value x ^^^ value y := by
  simp only [plus,value,RustGkrLayer.canonical,ScalarBridge.plus_eq]

theorem different (x y : ops.F192) :
    core.cmp.PartialEq.ne.trait_default ops.F192.Insts.CoreCmpPartialEqF192 x y =
      ok (!(value x == value y)) := by
  simp only [core.cmp.PartialEq.ne.trait_default,core.cmp.PartialEq.ne.default,
    ops.F192.Insts.CoreCmpPartialEqF192.eq,RustReduction.equal]
  simp
  exact Bool.eq_iff_iff.mpr (by simp)

def start (active constant x y z low high beta : ops.F192) :=
  plus (plus (times active constant) x)
    (times beta (plus y (times beta (plus z (times beta (plus low (times beta high)))))))

theorem start_value (active constant x y z low high beta : ops.F192) :
    value (start active constant x y z low high beta) =
      Algebra.mul (value active) (value constant) ^^^
        Algebra.poly [value x,value y,value z,value low,value high] (value beta) := by
  have hz : Algebra.mul (value beta) 0 = 0 := by
    rw [value,← ScalarBridge.zero_scalar,← ScalarBridge.times_scalar,ScalarBridge.times_zero]
  simp only [start,plus_value,times_value,Algebra.poly,List.foldr_cons,List.foldr_nil,
    hz,Nat.xor_zero,Nat.xor_assoc]

end
end RustGkrControl
