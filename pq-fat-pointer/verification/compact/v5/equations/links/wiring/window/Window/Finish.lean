module
public import Window.Patch
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge RustEval.Lookup FatPointer Wiring
open scoped FlatTranspose
noncomputable section

structure Machine extends Backend where
  reduce : Deferred.Acc → Result E
  reduce_ok : ∀ a, reduce a = ok (Deferred.finish a)

def laptopX86 : Machine where
  toBackend := x86
  reduce a := do
    let r ← RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨RustMixed.coeffs a⟩
    ok (RustXmm.toE r)
  reduce_ok a := by simp only [RustMixed.reduce_ok,bind_ok]; rfl

def laptopApple : Machine where
  toBackend := apple
  reduce a := do
    let r ← RustArm.reduce ⟨RustMixed.coeffs a⟩
    ok (RustArm.toE r)
  reduce_ok a := by simp only [RustArm.reduce_ok,bind_ok]; rfl

def accumulate (m : Machine) (a : Coeff) (c : Col → E) (v : E) : List Col → Result E
  | [] => ok v
  | j::js => do
    let r ← m.reduce (RustEval.get a j)
    let x ← m.product r (c j)
    accumulate m a c (v+x) js

theorem accumulate_ok (m : Machine) (a : Coeff) (c : Col → E) (v : E) (js : List Col) :
    accumulate m a c v js =
      ok (v + (js.map fun j => c j * Deferred.finish (RustEval.get a j)).sum) := by
  induction js generalizing v with
  | nil => simp [accumulate]
  | cons j js ih => rw [accumulate,m.reduce_ok,bind_ok,m.scalar_ok,bind_ok,ih,List.map_cons,
      List.sum_cons,add_assoc,mul_comm (Deferred.finish _)]

def reducedDot (m : Machine) (a : Coeff) (c : Col → E) := accumulate m a c 0 (List.finRange 18)

theorem reduced_dot_ok (m : Machine) (a : Coeff) (c : Col → E) :
    reducedDot m a c = ok (Wiring.dot c (fun j => Deferred.finish (RustEval.get a j))) := by
  rw [reducedDot,accumulate_ok,zero_add,← List.sum_toFinset _ (List.nodup_finRange 18),
    List.toFinset_finRange]
  rfl

def column (m : Machine) (s : Evaluation) (c : Col → E) (b : Col) : Result E := do
  let w ← m.product (RustEval.get (adjusted s).1 b) (c b)
  if h : 14 ≤ b.val then
    let y ← reducedDot m (RustEval.get s.copies ⟨b.val-14,show b.val - 14 < 4 by omega⟩) c
    ok (w+y)
  else ok w

theorem column_ok (m : Machine) (s : Evaluation) (c : Col → E) (b : Col) :
    column m s c b = ok (Wiring.finish (accounts s) c b) := by
  rw [column,m.scalar_ok,bind_ok,(adjusted_eq s b).1,mul_comm, Wiring.finish]
  by_cases h : 14 ≤ b.val
  · let k : Lane := ⟨b.val-14,by omega⟩
    have hb : b = output k := Fin.ext (show b.val = 14 + (b.val-14) by omega)
    rw [dite_eq_left h,reduced_dot_ok,bind_ok,Finset.sum_eq_single k]
    · rw [show hit (F := E) b (output k) = 1 from ite_eq_left hb,one_mul]
      rfl
    · intro l _ hn
      have miss : b ≠ output l := by
        intro eq
        apply hn
        have ee := congrArg Fin.val (eq.symm.trans hb)
        simp only [output,Nat.add_right_inj] at ee
        exact Fin.ext ee
      simp [hit,miss]
    · simp
  · rw [dite_eq_right h,Finset.sum_eq_zero,add_zero]
    intro l _
    have miss : b ≠ output l := fun e => h (by rw [e,output]; simp)
    simp [hit,miss]

def columnsOut (m : Machine) (s : Evaluation) (c : Col → E) : List Col → Result (List E)
  | [] => ok []
  | b::bs => do
    let x ← column m s c b
    let y ← columnsOut m s c bs
    ok (x::y)

theorem columns_ok (m : Machine) (s : Evaluation) (c : Col → E) (bs : List Col) :
    columnsOut m s c bs = ok (bs.map (Wiring.finish (accounts s) c)) := by
  induction bs with
  | nil => rfl
  | cons b bs ih => rw [columnsOut,column_ok,bind_ok,ih,bind_ok,List.map_cons]

def inspect (m : Machine) (s : Evaluation) (c : Col → E) : Result (Option (E × List E)) := do
  if s.destinations.overlap = 0#u32 then
    let w ← columnsOut m s c (List.finRange 18)
    let k ← reducedDot m (adjusted s).2 c
    ok (some (k,w))
  else ok none

def toList (v : Amount) := (v.1,(List.finRange 18).map v.2)

theorem inspect_ok (m : Machine) (s : Evaluation) (c : Col → E) :
    inspect m s c = ok ((checked s c).map toList) := by
  rw [inspect,checked]
  split
  · rw [columns_ok,bind_ok,reduced_dot_ok,bind_ok,funext (fun b => (adjusted_eq s b).2)]
    rfl
  · rfl
end
end RustEval.Window
