module
import all Init.Control.State
import all Init.Control.Option
public import ReadMove

/-!
Group front-only transitions up to each opening. In particular, all
scalar reads, nonce and position sampling preserve the stored path
invariant, even if the current suffix also contains sibling hashes.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 860000
set_option maxRecDepth 2000

private theorem loop {α β : Type} {xs : List α} {s : β}
    {f : α → β → Walk (ForInStep β)} (step : ∀ a x, Front (f a x)) :
    Front (forIn xs s f) := by
  induction xs generalizing s with
  | nil =>
    rw [List.forIn_nil]
    exact returned _
  | cons x xs ih =>
    rw [List.forIn_cons]
    refine (step x s).bind ?_
    rintro (_ | s)
    · exact returned _
    · exact ih

private theorem test (p : Prop) [Decidable p] : Front (guard p) := by
  intro c a d h
  have failed : (failure : Walk Unit).run c = none := rfl
  by_cases pos : p <;> simp [guard,pos,failed] at h
  subst d
  exact Move.refl _

theorem values (n : Nat) : Front (readScalars n) := by
  simp only [readScalars,_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  exact (loop (fun _ _ => scalar_one.bind (fun _ => returned _))).bind (fun _ => returned _)

theorem challenges (n : Nat) : Front (draw n) := by
  simp only [draw,_root_.Std.Legacy.Range.forIn_eq_forIn_range',discard,bind_assoc,pure_bind]
  exact (loop (fun _ _ => draw_one.bind (fun _ => returned _))).bind (fun _ => returned _)

theorem batches (n w : Nat) : Front (rounds n w) := by
  simp only [rounds,_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  exact (loop (fun _ _ => (values w).bind (fun _ => (challenges 1).bind
    (fun _ => returned _)))).bind (fun _ => returned _)

theorem queries (v : FlatProtocol.Level) : Front (positions v) := by
  simp only [positions,_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  refine (test _).bind (fun _ => Front.bind (loop ?_) (fun _ => returned _))
  intro i xs
  exact draw_one.bind (fun _ =>
    (loop (fun _ _ => returned _)).bind (fun _ => returned _))

theorem front_opening (n : Nat) : Front (TapeOod.opening n) := by
  unfold TapeOod.opening
  exact root_one.bind (fun r => (challenges _).bind (fun _ =>
    (values _).bind (fun _ => returned r)))

theorem body (g : Shape) : Front (TapeSchedule.body g) := by
  unfold TapeSchedule.body
  refine Front.bind (challenges (1+g.logCalls)) (fun _ => ?_)
  refine Front.bind (batches g.logCalls 3) (fun _ => ?_)
  refine Front.bind (batches 14 2) (fun _ => ?_)
  refine Front.bind (values 3) (fun _ => ?_)
  refine Front.bind (challenges 4) (fun _ => ?_)
  refine Front.bind (values 2) (fun _ => ?_)
  refine Front.bind (challenges 1) (fun _ => ?_)
  refine Front.bind (batches 8 2) (fun _ => ?_)
  refine Front.bind (values 64) (fun _ => ?_)
  refine Front.bind (challenges 64) (fun _ => ?_)
  refine Front.bind (batches g.highLog 2) (fun _ => ?_)
  refine Front.bind (values 64) (fun _ => ?_)
  refine Front.bind (challenges (g.logCalls+18)) (fun _ => ?_)
  refine Front.bind (batches g.logCalls 2) (fun _ => ?_)
  refine Front.bind (values 32) (fun _ => ?_)
  refine Front.bind (challenges 5) (fun _ => ?_)
  refine Front.bind (values g.groups) (fun _ => ?_)
  exact challenges 17

theorem prelude (g : Shape) : Front (FrontReader.reference g) := by
  unfold FrontReader.reference
  exact (front_opening g.mu).bind (fun r => (body g).bind (fun _ => returned r))

theorem after_prelude (g : Shape) (p : Slice U8) (iv seed : Root)
    (mode : Bool) {v : Bytes} {d : Cursor} {u : T}
    (run : (FrontReader.reference g).run (initial g iv seed p) = some (v,d))
    (state : FrontReader.State u d) (empty : u.read.openings.val = []) :
    Paths (bytes p) u d := by
  obtain ⟨t,init,start,_,unused,_⟩ := found (FrontReader.start g p iv seed mode)
  have paths := Paths.start g iv seed p mode
  rw [init,spec_ok] at paths
  have same : (view t.read).openings = (view u.read).openings := by
    simp [view,unused,empty]
  exact (prelude g _ _ _ run).keep start.window state.window same paths

end Compact.Portable.ReadStore
