module
import all Init.Control.State
import all Init.Control.Option
public import ReaderNonce
public import TapeSchedule

/-!
A native reader keeps one unread slice. The independent cursor splits it
at the front budget and stores the remaining back bytes in reverse.
Transfer the callback results at a caller-supplied boundary. On success
the result identifies the same native unread bytes, buffer, event order
and pending challenge as the joined successor cursor.
-/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce PhysicalTape
set_option maxHeartbeats 500000

structure Window (t : T) (c : Cursor) : Prop where
  unread : bytes t.proof = c.front ++ c.back.reverse
  ready : Represents t.sponge.state c.sponge
  cached : t.sponge.ground.map scalar = c.ground

def empty : Slice U8 := Slice.from [] (Nat.zero_le _)

theorem Window.view_eq {t : T} {c : Cursor} (w : Window t c) :
    view (physical t empty c.events) c.sponge = TapeOod.joined c := by
  simp [view,physical,TapeOod.joined,w.unread,w.cached,show bytes empty = [] by rfl]

theorem Window.clear {t : T} {c : Cursor} (w : Window t c)
    (ready : TapeSchedule.Ready 24 c) : t.sponge.ground = none := by
  have h := w.cached.trans ready.clean
  simpa using h

def joinResult {α : Type} (r : Option (α × Cursor)) : Option (α × Cursor) :=
  r.map (fun p => (p.1,TapeOod.joined p.2))

private theorem failed (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem joined_grind (c : Cursor) (budget : 24 ≤ c.front.length ∨ c.back = []) :
    grind.run (TapeOod.joined c) = joinResult (grind.run c) := by
  by_cases fits : 24 ≤ c.front.length
  · have both : 24 ≤ c.front.length + c.back.length := by omega
    simp [joinResult,TapeOod.joined,grind,takeFront,guard,fits,both,
      List.take_append_of_le_length fits,List.drop_append_of_le_length fits]
    split <;> simp [failed]
    split <;> simp [failed]
  · have noBack := budget.resolve_left fits
    simp [joinResult,TapeOod.joined,grind,takeFront,guard,noBack,fits,failed]

private theorem joined_value (c : Cursor) (budget : 24 ≤ c.front.length ∨ c.back = []) :
    readScalar.run (TapeOod.joined c) = joinResult (readScalar.run c) := by
  by_cases fits : 24 ≤ c.front.length
  · have both : 24 ≤ c.front.length + c.back.length := by omega
    simp [joinResult,TapeOod.joined,readScalar,takeFront,guard,fits,both,
      List.take_append_of_le_length fits,List.drop_append_of_le_length fits]
  · have noBack := budget.resolve_left fits
    simp [joinResult,TapeOod.joined,readScalar,takeFront,guard,noBack,fits,failed]

theorem checked17_window (t : T) (c : Cursor) (w : Window t c)
    (ready : TapeSchedule.Ready 24 c) (room : Space t) (checked : t.checked = true) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      Related (nonceView t out empty c.events) (joinResult (grind.run c)) ⦄ := by
  have h := checked17_reference t c.sponge w.ready (w.clear ready) room checked empty c.events
  rw [w.view_eq,joined_grind c ready.budget] at h
  exact h

theorem sample_window (t : T) (c : Cursor) (w : Window t c) :
    transcript.Transcript.sample t ⦃ out =>
      let x := scalar out.1
      Related (some (x,physical out.2 empty (.challenge x :: c.events)))
        (joinResult (challenge.run c)) ⦄ := by
  have h := sample_reference t c.sponge w.ready empty c.events
  have eq : challenge.run (TapeOod.joined c) = joinResult (challenge.run c) := by
    simp [joinResult,challenge,TapeOod.joined]
  rw [w.view_eq,eq] at h
  exact h

theorem value_window (t : T) (c : Cursor) (w : Window t c)
    (ready : TapeSchedule.Ready 24 c) (room : Space t) :
    transcript.Transcript.next_scalar t ⦃ out =>
      Related (valueView out empty c.events) (joinResult (readScalar.run c)) ⦄ := by
  have h := value_reference t c.sponge w.ready (w.clear ready) room empty c.events
  rw [w.view_eq,joined_value c ready.budget] at h
  exact h

/-- Continue at the original split boundary. No back bytes were consumed. -/
theorem resume {α : Type} {x : α} {t : T} {es : List Event} {q : Option (α × Cursor)}
    (h : Related (some (x,physical t empty es)) (joinResult q)) :
    ∃ c, q = some (x,c) ∧ Window t c ∧ es = c.events := by
  obtain ⟨s,rep,eq⟩ := h
  cases q with
  | none => simp [joinResult] at eq
  | some p =>
    obtain ⟨y,c⟩ := p
    change some (y,TapeOod.joined c) = some (x,view (physical t empty es) s) at eq
    obtain ⟨rfl,v⟩ := Prod.mk.inj (Option.some.inj eq)
    have chain : c.sponge = s := congrArg Cursor.sponge v
    rw [← chain] at rep
    exact ⟨c,rfl,⟨congrArg Cursor.front v.symm,rep,congrArg Cursor.ground v.symm⟩,
      congrArg Cursor.events v.symm⟩

end Compact.Portable.ReaderNonce
