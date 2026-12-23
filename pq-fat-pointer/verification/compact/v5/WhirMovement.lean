module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all NativePositions
import all WhirPicked
public import WhirFlow

/-! Travel records the exact cursor before and after a successful
    piece of the independent reader, keeping all intermediate steps.
    Only a grinding step may create a pending sample, and supported
    position readers always consume at least one challenge. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open FlatSpec FlatProtocol WhirTape
set_option maxHeartbeats 1300000

def Travel (roots : Roots) (c d : Cursor) : Prop :=
  (∃ es, Flow roots c es d) ∧ d.ground = none

variable {roots : Roots} {c a b d : Cursor} {es : List Event}

theorem Travel.emit (h : Travel roots c d) (event : Delta c d es) :
    Flow roots c es d := by
  obtain ⟨⟨xs,flow⟩,_⟩ := h
  rw [← List.append_cancel_left (flow.events.symm.trans event)]
  exact flow

theorem Travel.then_ (f : Travel roots c a) (g : Travel roots a b) : Travel roots c b := by
  obtain ⟨⟨_,first⟩,_⟩ := f
  obtain ⟨⟨_,last⟩,clean⟩ := g
  exact ⟨⟨_,first.append last⟩,clean⟩

private theorem repeated {op : Walk Unit} (n : Nat)
    (one : ∀ {c d : Cursor}, c.ground = none → op.run c = some ((),d) → Travel roots c d)
    (clean : c.ground = none) (h : (TapeSchedule.repeatWalk n op).run c = some ((),d)) :
    Travel roots c d := by
  have go (i count : Nat) {c : Cursor} (clear : c.ground = none)
      (h : (do for _ in List.range' i count do op : Walk Unit).run c = some ((),d)) :
      Travel roots c d := by
    induction count generalizing i c with
    | zero =>
      simp only [List.range'_zero,List.forIn_nil,pure_bind,StateT.run_pure] at h
      rw [←(Prod.mk.inj (Option.some.inj h)).2]
      exact ⟨⟨[],.nil⟩,clear⟩
    | succ n ih =>
      simp only [List.range'_succ,List.forIn_cons,bind_assoc,pure_bind] at h
      obtain ⟨_,b,step,later⟩ := steps h
      have first := one clear step
      exact first.then_ (ih (i+1) first.2 later)
  apply go 0 n clean
  simpa only [TapeSchedule.repeatWalk,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using h

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem travelValues {n : Nat} (clean : c.ground = none)
    (run : (readScalars n).run c = some ((),d)) : Travel roots c d := by
  refine repeated (op := readScalar) n ?_ clean run
  intro a b clear step
  by_cases fits : 24 ≤ a.front.length
  · simp [readScalar,takeFront,guard,fits] at step
    subst b
    exact ⟨⟨_,.cons (.value clear fits) .nil⟩,clear⟩
  · simp [readScalar,takeFront,guard,fits,fail] at step

theorem travelDraws (n : Nat) (c : Cursor) (clean : c.ground = none ∨ 0 < n) :
    Travel roots c (TapeOod.draws n c) := by
  induction n generalizing c with
  | zero => exact ⟨⟨[],.nil⟩,clean.resolve_right (by omega)⟩
  | succ n ih =>
    obtain ⟨⟨es,h⟩,clear⟩ := ih (TapeOod.advance c) (.inl rfl)
    exact ⟨⟨_,.cons (.sample rfl) h⟩,clear⟩

theorem travelRounds {n : Nat} (clean : c.ground = none)
    (run : (rounds n 2).run c = some ((),d)) : Travel roots c d := by
  refine repeated (op := do readScalars 2; draw 1) n ?_ clean ?_
  · intro a b clear step
    obtain ⟨_,x,first,later⟩ := steps step
    rw [TapeOod.draw_run] at later
    rw [← (Prod.mk.inj (Option.some.inj later)).2]
    exact (travelValues clear first).then_ (travelDraws 1 x (.inr (by decide)))
  · simpa only [rounds,TapeSchedule.repeatWalk,bind_assoc,pure_bind] using run

theorem travelOpening {n : Nat} {root : Bytes} (clean : c.ground = none)
    (run : (TapeOod.opening n).run c = some (root,d)) : Travel roots c d := by
  rw [TapeOod.opening_run] at run
  split at run
  · rename_i fits
    obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Option.some.inj run)
    obtain ⟨⟨es,flow⟩,clear⟩ := travelDraws (roots := roots) n (TapeOod.rootState c) (.inl clean)
    have left : 24 ≤ (TapeOod.draws n (TapeOod.rootState c)).front.length := by
      rw [(TapeOod.draws_shape _ _).1]
      simp [TapeOod.rootState]
      omega
    exact ⟨⟨_,.cons (.digest clean (by omega)) (flow.append (.cons (.value clear left) .nil))⟩,clear⟩
  · contradiction

end Compact.Portable.WhirFlow
