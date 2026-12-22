module
import all Init.Control.State
import all Init.Control.Option
public import WhirParse
public import WhirPicked

/-! The nonce, queries, possible mixing scalar, and opening are tied to
    one contiguous execution.  The previous root is used for the opening,
    including when the transcript has already received the next root. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads
set_option maxHeartbeats 1250000

def waitForMix (v : FlatProtocol.Level) : Walk Unit :=
  if v.final then pure () else draw 1

def visit (v : FlatProtocol.Level) (root : Bytes) : Walk Unit := do
  grind
  let qs ← positions v
  waitForMix v
  openRows v root (v.folds == 6) qs

def Observed (root : Bytes) (v : FlatProtocol.Level) (q : Query) (c f : Cursor) : Prop :=
  ∃ b d e,
    grind.run c = some ((),b) ∧ b.events = .nonce q.nonce :: c.events ∧
    (positions v).run b = some (q.indices,d) ∧ Delta b d (q.draws.map Event.challenge) ∧
    (if v.final then q.mix = 0 ∧ e = d else challenge.run d = some (q.mix,e)) ∧
    (openRows v root (v.folds == 6) q.indices).run e = some ((),f) ∧
    f.events = .opening v q.indices q.rows :: e.events

def Authorized (root : Bytes) (v : FlatProtocol.Level) (q : Query) : Prop :=
  ∃ c f, Observed root v q c f

def payload (q : Query) (v : FlatProtocol.Level) (rest : List Event) : List Event :=
  q.draws.map Event.challenge ++ q.suffix v rest

structure Capture (root : Bytes) (v : FlatProtocol.Level) (q : Query) (c f : Cursor) : Prop where
  checked : Observed root v q c f
  length : q.draws.length = NativePositions.draws v
  queries : q.indices.length = v.count
  bounded : ∀ i ∈ q.indices, i < 2^v.depth
  rows : q.rows.length = q.indices.length

variable {root : Bytes} {v : FlatProtocol.Level} {q : Query} {c f : Cursor}

theorem Capture.reads (h : Capture root v q c f) (rest : List Event) :
    q.Reads v (payload q v rest) rest := by
  refine ⟨?_,h.queries,h.rows⟩
  have seen := parse_draws q.draws (q.suffix v rest)
  rw [h.length] at seen
  exact seen

theorem Capture.events (h : Capture root v q c f) (rest : List Event) :
    f.events.reverse ++ rest = c.events.reverse ++ (.nonce q.nonce :: payload q v rest) := by
  obtain ⟨b,d,e,_,nonce,_,draws,mix,_,answer⟩ := h.checked
  unfold Delta at draws
  cases last : v.final with
  | true =>
    simp only [last,ite_true] at mix
    rw [answer,mix.2]
    simp [draws,nonce,payload,Query.suffix,last]
  | false =>
    simp only [last,Bool.false_eq_true,ite_false] at mix
    have event : e.events = .challenge q.mix :: d.events := by
      have step : ∃ x, challenge.run d = some (x,TapeOod.advance d) ∧
          (TapeOod.advance d).events = .challenge x :: d.events := ⟨_,rfl,rfl⟩
      obtain ⟨x,eq,ev⟩ := step
      rw [mix] at eq
      obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Option.some.inj eq)
      exact ev
    simp [answer,event,draws,nonce,payload,Query.suffix,last]

theorem capture (depth : 0 < v.depth ∧ v.depth ≤ 64) (count : 0 < v.count)
    (h : (visit v root).run c = some ((),f)) :
    ∃ q, Capture root v q c f := by
  unfold visit at h
  obtain ⟨_,b,hg,later⟩ := steps h
  obtain ⟨qs,d,hp,later⟩ := steps later
  obtain ⟨_,e,hw,ho⟩ := steps later
  obtain ⟨n,nonce⟩ := ground hg
  obtain ⟨len,inside,xs,size,ev⟩ := picked depth hp
  have someIndex : qs ≠ [] := by intro no; simp [no] at len; omega
  obtain ⟨rows,answerLen,answer⟩ := answered someIndex inside ho
  have caseMix : ∃ mix, if v.final then mix = 0 ∧ e = d else challenge.run d = some (mix,e) := by
    unfold waitForMix at hw
    split at hw
    · rename_i eq
      simp [eq] at hw ⊢
      exact hw.symm
    · rename_i eq
      simp only [eq]
      rw [TapeOod.draw_run] at hw
      rw [← (Prod.mk.inj (Option.some.inj hw)).2]
      exact ⟨_,rfl⟩
  obtain ⟨mix,hm⟩ := caseMix
  exact ⟨⟨n,xs,mix,qs,rows⟩,⟨b,d,e,hg,nonce,hp,ev,hm,ho,answer⟩,size,len,inside,answerLen⟩

end Compact.Portable.WhirTape
