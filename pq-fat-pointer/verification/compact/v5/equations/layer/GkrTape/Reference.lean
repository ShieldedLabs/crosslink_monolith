module
import all Init.Control.State
import all Init.Control.Option
public import GkrTape.Plan

/-! The independent equations on the exact gate and word front segment.
    Keep the first gate equality separate from the final linear check. -/
@[expose] public section
namespace RustGkrTape
open FlatSpec FlatProtocol Compact.Portable
open FlatProtocol.Algebra
set_option maxHeartbeats 1900000
set_option maxRecDepth 2300

theorem read_layer_events (rs : List Round) (tail : List Event) :
    (Algebra.layer rs.length).run (rs.flatMap WhirTape.encode ++ tail) = some (rs,tail) := by
  induction rs with
  | nil => simp [Algebra.layer]
  | cons x xs ih =>
    have head : Algebra.layer (xs.length + 1) = (do
        let a ← value
        let c ← value
        let r ← sample
        let rest ← Algebra.layer xs.length
        return ⟨a,c,r⟩::rest) := by
      simp only [Algebra.layer,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,
        Function.comp_def,bind_assoc,pure_bind]
    rw [List.length_cons,head]
    have hv (v : Scalar) (es : List Event) : Algebra.value.run (.value v :: es) = some (v,es) := rfl
    have hs (v : Scalar) (es : List Event) : Algebra.sample.run (.challenge v :: es) = some (v,es) := rfl
    simp only [WhirTape.encode,List.flatMap_cons,List.cons_append,List.nil_append,
      StateT.run_bind,hv,hs,Option.bind_eq_bind,Option.bind,ih,StateT.run_pure]
    rfl

theorem read_value_events (xs : Point) (tail : List Event) :
    (many xs.length value).run (xs.map Event.value ++ tail) = some (xs,tail) := by
  induction xs with
  | nil => simp [many]
  | cons x xs ih =>
    have head : many (xs.length + 1) value = (do
        let y ← value
        let ys ← many xs.length value
        return y::ys) := by
      simp only [many,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,Function.comp_def]
    rw [List.length_cons,head]
    simp [value,pop] at ih ⊢
    rw [ih]

def Data.gate (q : Data) (claim : Scalar) : Bool :=
  fold q.gates claim == (mul q.x q.y ^^^ q.z)

def Data.linear (q : Data) (tables : Tables) (rho : Scalar) :=
  tables.gates rho (q.gates.map Round.t) q.memory q.beta

def weight (active : Nat) (callPoint : Point) : Scalar :=
  sum ((List.range active).map (atIndex callPoint))

def Data.initial (q : Data) (tables : Tables) (active : Nat) (rho : Scalar) (callPoint : Point) :=
  mul (weight active callPoint) (q.linear tables rho #[] 1) ^^^
    poly [q.x,q.y,q.z,q.low,q.high] q.beta

def Data.point (q : Data) := q.words.map Round.t

def Data.row (q : Data) : Array Scalar :=
  ((List.range 256).flatMap fun i => q.slices.map (mul (atIndex q.point i))).toArray

def Data.terminal (q : Data) (tables : Tables) (active : Nat) (rho : Scalar)
    (callPoint : Point) : Bool :=
  fold q.words (q.initial tables active rho callPoint) == q.linear tables rho q.row 0

theorem Data.after_calls (q : Data) (tables : Tables) (active : Nat) (rho claim : Scalar)
    (callPoint : Point) (tail : List Event) :
    (RustStackIntro.afterCalls tables active rho claim callPoint).run (q.events ++ tail) =
      if q.gate claim then
        if q.terminal tables active rho callPoint then
          some ((q.point ++ callPoint,q.slices),tail)
        else none
      else none := by
  have gate := read_layer_events q.gates
  have word := read_layer_events q.words
  have mem := NativeInitial.draw_events q.memory
  have limbs := read_value_events [q.low,q.high]
  have slices := read_value_events q.slices
  rw [q.gate_count] at gate
  rw [q.word_count] at word
  rw [q.memory_count] at mem
  rw [q.slice_count] at slices
  have hv (v : Scalar) (es : List Event) : Algebra.value.run (.value v :: es) = some (v,es) := rfl
  have hs (v : Scalar) (es : List Event) : Algebra.sample.run (.challenge v :: es) = some (v,es) := rfl
  have limbsRead (es : List Event) :
      (many 2 value).run (.value q.low :: .value q.high :: es) = some ([q.low,q.high],es) := limbs es
  have stopped (es : List Event) : (failure : Read Unit).run es = none := rfl
  have same (answer : Bool) (es : List Event) :
      (guard (answer = true) : Read Unit).run es =
        if answer then some ((),es) else none := by
    cases answer <;> simp [guard,stopped]
  by_cases h : q.gate claim = true
  · unfold Data.gate at h
    by_cases end_ : q.terminal tables active rho callPoint = true
    all_goals
      unfold Data.terminal Data.initial Data.linear Data.row Data.point weight at end_
      simp only [RustStackIntro.afterCalls,events,after_gate,words_log,Data.terminal,
        Data.gate,Data.initial,Data.linear,Data.row,Data.point,weight,List.cons_append,
        List.append_assoc,List.nil_append,StateT.run_bind,gate,hv,Option.bind_eq_bind,
        Option.bind,same,mem,limbsRead,hs,word,slices,h,end_,ite_true,Bool.false_eq_true,ite_false,
        StateT.run_pure,Option.pure_def]
  · unfold Data.gate at h
    simp only [RustStackIntro.afterCalls,events,Data.gate,List.cons_append,List.append_assoc,
      StateT.run_bind,gate,hv,Option.bind_eq_bind,Option.bind,same,h,Bool.false_eq_true,ite_false]

end RustGkrTape
