module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import WhirEvents

/-! The initial digest, out-of-domain draws, and constraint-system reads
    contain no Merkle path events.  Their exact words remain in the log. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1200000

def NoPath (f : Walk Unit) : Prop :=
  ∀ {c d}, f.run c = some ((),d) →
    ∃ xs, Delta c d xs ∧ xs.flatMap ReadStore.metadata = []

private theorem clean_draw (n : Nat) : NoPath (draw n) := by
  intro c d run
  obtain ⟨xs,_,eq⟩ := draws n c
  rw [TapeOod.draw_run] at run
  obtain ⟨_,rfl⟩ := Prod.mk.inj (Option.some.inj run)
  exact ⟨_,eq,by simp [List.flatMap_map,ReadStore.metadata]⟩

private theorem clean_values (n : Nat) : NoPath (readScalars n) := by
  intro c d run
  obtain ⟨xs,_,eq⟩ := values run
  exact ⟨_,eq,by simp [List.flatMap_map,ReadStore.metadata]⟩

private theorem chain {f : Walk Unit} {g : Unit → Walk Unit}
    (a : NoPath f) (b : NoPath (g ())) : NoPath (f >>= g) := by
  intro c d h
  obtain ⟨_,t,step,later⟩ := steps h
  obtain ⟨xs,x,clean⟩ := a step
  obtain ⟨ys,y,endClean⟩ := b later
  exact ⟨_,x.then_ y,by simp [clean,endClean]⟩

private theorem clean_rounds (n w : Nat) : NoPath (rounds n w) := by
  have loop (i count : Nat) : NoPath (do
      for _ in List.range' i count do
        readScalars w
        draw 1) := by
    induction count generalizing i with
    | zero =>
      intro c d h
      simp at h
      exact ⟨[],by simp [Delta,h],rfl⟩
    | succ n ih =>
      simp only [List.range'_succ,List.forIn_cons,bind_assoc,pure_bind]
      exact chain (clean_values _) (chain (clean_draw 1) (ih (i+1)))
  intro c d h
  apply loop 0 n
  simpa only [rounds,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using h

theorem clean_body (g : Shape) : NoPath (TapeSchedule.body g) := by
  unfold TapeSchedule.body
  apply chain (clean_draw _)
  apply chain (clean_rounds _ _)
  apply chain (clean_rounds _ _)
  apply chain (clean_values _)
  apply chain (clean_draw _)
  apply chain (clean_values _)
  apply chain (clean_draw _)
  apply chain (clean_rounds _ _)
  apply chain (clean_values _)
  apply chain (clean_draw _)
  apply chain (clean_rounds _ _)
  apply chain (clean_values _)
  apply chain (clean_draw _)
  apply chain (clean_rounds _ _)
  apply chain (clean_values _)
  apply chain (clean_draw _)
  apply chain (clean_values _)
  exact clean_draw 17

theorem clean_opening {n : Nat} {c d : Cursor} {root : Bytes}
    (h : (TapeOod.opening n).run c = some (root,d)) :
    d.events.reverse.flatMap ReadStore.metadata = c.events.reverse.flatMap ReadStore.metadata := by
  obtain ⟨xs,x,len,eq⟩ := opening h
  unfold Delta at eq
  simp [eq,List.flatMap_map,ReadStore.metadata]

end Compact.Portable.WhirTape
