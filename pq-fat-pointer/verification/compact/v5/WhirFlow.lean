module
import all Init.Control.State
import all Init.Control.Option
import all TapeOod
public import WhirCapture

/-! Evidence carried by the actual byte cursor at each equation callback.
    Every opening uses a root indexed by the number of variables remaining.
    This binds the checked opening to the same back bytes as all other steps. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript ReadStore WhirHost
set_option maxHeartbeats 1350000
set_option maxRecDepth 2000

abbrev Roots := Nat → Bytes

inductive Step (roots : Roots) : Cursor → Event → Cursor → Prop
  | digest {c : Cursor} (clear : c.ground = none) (fits : 32 ≤ c.front.length) :
    Step roots c (.digest (c.front.take 32)) (TapeOod.rootState c)
  | value {c : Cursor} (clear : c.ground = none) (fits : 24 ≤ c.front.length) :
    Step roots c (.value (low 24 (c.front.take 24))) (TapeOod.valueState c)
  | sample {c : Cursor} {x : Scalar}
      (read : challenge.run c = some (x,TapeOod.advance c)) :
    Step roots c (.challenge x) (TapeOod.advance c)
  | grind17 {c d : Cursor} {n : Nat} (clear : c.ground = none)
      (read : grind.run c = some ((),d)) (logged : d.events = .nonce n :: c.events) :
    Step roots c (.nonce n) d
  | rows {c d : Cursor} {v : FlatProtocol.Level} {qs : List Nat} {ys : List Bytes}
      (clear : c.ground = none)
      (read : (openRows v (roots v.remaining) (v.folds == 6) qs).run c = some ((),d))
      (logged : d.events = .opening v qs ys :: c.events) :
    Step roots c (.opening v qs ys) d

theorem Step.event {roots : Roots} {c d : Cursor} {e : Event} (h : Step roots c e d) :
    d.events = e :: c.events := by
  cases h with
  | digest | value => rfl
  | sample read =>
    have obs : ∃ x, challenge.run c = some (x,TapeOod.advance c) ∧
        (TapeOod.advance c).events = .challenge x :: c.events := ⟨_,rfl,rfl⟩
    obtain ⟨x,eq,seen⟩ := obs
    rw [read] at eq
    obtain ⟨rfl,_⟩ := Prod.mk.inj (Option.some.inj eq)
    exact seen
  | grind17 _ _ e | rows _ _ e => exact e

inductive Flow (roots : Roots) : Cursor → List Event → Cursor → Prop
  | nil {c} : Flow roots c [] c
  | cons {c b d e es} (head : Step roots c e b) (tail : Flow roots b es d) :
    Flow roots c (e::es) d

variable {roots : Roots} {c b d : Cursor} {xs ys : List Event}

theorem Flow.append (a : Flow roots c xs b) (h : Flow roots b ys d) :
    Flow roots c (xs ++ ys) d := by
  induction a with
  | nil => exact h
  | cons head _ ih => exact .cons head (ih h)

theorem Flow.events (p : Flow roots c xs d) : WhirTape.Delta c d xs := by
  induction p with
  | nil => simp [WhirTape.Delta]
  | cons head _ ih => exact (WhirTape.Delta.one head.event).then_ ih

structure Active (tail : Bytes) (t : T) (c : Cursor) : Prop where
  state : FrontReader.State t c
  checked : t.checked = true
  paths : Paths tail t c

variable {tail : Bytes} {t u : T} {log : Log} {es : List Event} {e : Event}

theorem Active.ready (a : Active tail t c) {n : Nat} (clear : c.ground = none)
    (size : n ≤ c.front.length) : TapeSchedule.Ready n c := by
  have h := a.state.count
  unfold Bounded at h
  rw [a.state.window.unread,List.length_append,List.length_reverse] at h
  exact ⟨.inl size,by omega,clear⟩

theorem Active.move (a : Active tail t c) (next : FrontReader.State u b)
    (same : FrontReader.Kept t u) (move : Move c b) : Active tail u b :=
  ⟨next,same.mode.trans a.checked,move.keep a.state.window next.window
    (congrArg (fun os => os.val.map ReadStore.opening) same.openings.symm) a.paths⟩

structure Input where
  tail : Bytes
  roots : Roots
  finish : Cursor
  first : Log
  stored : represents capture tail first finish.events.reverse
  empty : finish.front = [] ∧ finish.back = [] ∧ finish.ground = none

def Progress (p : Input) (t : T) (es : List Event) : Prop :=
  ∃ c, Active p.tail t c ∧ Flow p.roots c es p.finish

private theorem saved_eq (h : represents capture tail log es) :
    ∃ rest, (saved es).run tail = some ((view log).openings,rest) := by
  unfold represents capture at h
  cases step : (saved es).run tail with
  | none => simp [step] at h
  | some pair =>
    obtain ⟨os,left⟩ := pair
    simp only [step,Option.bind_eq_bind,Option.bind,guard] at h
    split at h
    · contradiction
    · have eq := congrArg Contents.openings (Option.some.inj (show some _ = some (view log) from h))
      exact ⟨left,by rw [←eq]⟩

theorem Progress.seen {p : Input} (h : Progress p t es) : Prefix p.first t.read es := by
  obtain ⟨c,a,flow⟩ := h
  have recorded := p.stored
  have order := flow.events
  unfold WhirTape.Delta at order
  rw [order] at recorded
  refine ⟨?_,?_⟩
  · have words := (ReadStore.observed recorded).1
    rw [List.flatMap_append] at words
    rw [a.state.tracks]
    exact words.symm
  · obtain ⟨rest,all⟩ := saved_eq recorded
    obtain ⟨used,prior,_⟩ := a.paths
    rw [saved_append] at all
    cases unread : (saved es).run (used ++ bytes t.proof) with
    | none => simp [prior,unread] at all
    | some pair =>
      obtain ⟨os,left⟩ := pair
      simp [prior,unread] at all
      exact ⟨os,all.1,saved_order _ _ _ _ unread⟩

theorem Progress.room {p : Input} {v : FlatProtocol.Level} {qs : List Nat} {rows : List Bytes}
    (h : Progress p t (.opening v qs rows :: es)) : t.read.openings.val.length < Usize.max := by
  obtain ⟨os,entries,labels⟩ := h.seen.openings
  have count := congrArg List.length entries
  have slots := congrArg List.length labels
  simp [view] at count
  simp [metadata] at slots
  have cap := p.first.openings.property
  omega

end Compact.Portable.WhirFlow
