module
import all Init.Control.State
import all Init.Control.Option
public import NativeInitial
public import NativeOpeningLaw

/-! The arithmetic prefix reads exactly the native challenges and OOD
    value, leaving every later WHIR event untouched. Once the remaining
    body has been consumed, its actual checked tape supplies the opening
    fields at the second pass boundary. -/
@[expose] public section
namespace Compact.Portable.NativeInitial
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open FlatProtocol.Algebra ReaderNonce
set_option maxHeartbeats 1650000
set_option maxRecDepth 2400

variable {k : Nat} {seed raw root : Bytes} {earlier : List Event}
    {b last : Cursor} {digest : Root} {z : alloc.vec.Vec E} {x : E} {rest : List Event}

theorem draw_events (xs : Point) (tail : List Event) :
    (many xs.length Algebra.sample).run (xs.map Event.challenge ++ tail) = some (xs,tail) := by
  induction xs with
  | nil => simp [many]
  | cons x xs ih =>
    have head : many (xs.length + 1) Algebra.sample = (do
        let y ← Algebra.sample
        let ys ← many xs.length Algebra.sample
        return y::ys) := by
      simp only [many,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,Function.comp_def]
    rw [List.length_cons,head]
    simp [Algebra.sample,pop] at ih ⊢
    rw [ih]

theorem Observed.pull {α : Type}
    (h : Observed k seed raw root earlier digest z x b last rest)
    (es : List Event) (next : Point → Scalar → Algebra.Read α) :
    (do
      Algebra.root
      let q ← many (shape k).mu Algebra.sample
      let a ← Algebra.value
      next q a).run (earlier ++ es) =
    (next (WhirBatch.point (WhirFlow.vector z))
      (ScalarBridge.scalar (WhirFlow.element x))).run (rest ++ es) := by
  have same := draw_events (z.val.map scalar) (.value (scalar x) :: (rest ++ es))
  rw [List.length_map,h.length] at same
  rw [h.split,h.events,WhirFlow.vector_agreement,WhirFlow.agreement]
  simp only [front,List.cons_append,List.append_assoc,List.nil_append]
  have hr (xs : List Event) : Algebra.root.run (.digest root :: xs) = some ((),xs) := rfl
  have hv (xs : List Event) : Algebra.value.run (.value (scalar x) :: xs) = some (scalar x,xs) := rfl
  simp only [StateT.run_bind,hr,Option.bind_eq_bind,Option.bind,same,hv]

def remaining (tables : Tables) (g : Shape) (s : Statement) (r : Roster s) (hints : Bytes)
    (point : Point) (ood : Scalar) : Algebra.Read (Scalar × Weight) := do
  let (q,raw) ← compression tables g (561*s.signers.card)
  let (p,slices) ← pack g q raw
  let claims ← link tables g s r hints
  let random ← many 16 Algebra.sample
  let alpha ← Algebra.sample
  return ring p slices random alpha (claims ++ [(point,ood)])

theorem Observed.reduce (h : Observed k seed raw root earlier digest z x b last rest)
    (tables : Tables) (s : Statement) (r : Roster s) (hints : Bytes) (es : List Event) :
    (NativeReduce.reduce tables (shape k) s r hints).run (earlier ++ es) =
    (remaining tables (shape k) s r hints (WhirBatch.point (WhirFlow.vector z))
      (ScalarBridge.scalar (WhirFlow.element x))).run (rest ++ es) :=
  h.pull es (remaining tables (shape k) s r hints)

theorem Observed.finish (h : Observed k seed raw root earlier digest z x b last rest)
    {t : T} (pending : Pending raw last t [])
    (g : RustExit.witness.StackShape) (target : ScalarBridge.E) (f : NativeExit.Basis)
    (basis : Weight) (hm : g.mu.val = (shape k).mu) (hw : g.n_lanes.val = (shape k).lanes)
    (applies : NativeExit.Applies f (shape k).mu basis) :
    NativeExit.Opening k seed raw root earlier ⟨t,g,digest,target,f⟩ basis := by
  have done := pending.done
  refine ⟨hm,hw,h.digest_eq,done.active.checked,⟨b,last,h.opened,h.constraints,h.order,
    done.active.state.window⟩,done.counter,?_,done.paths,applies⟩
  · rw [h.order]
    exact done.active.state.tracks

end Compact.Portable.NativeInitial
