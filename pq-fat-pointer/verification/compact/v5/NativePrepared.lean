module
import all Init.Control.State
public import NativeOpeningLaw
public import WhirReady

/-!
All pre-WHIR reads are from the front. Their payload sizes pay for every
stored entry and leave the same back-window for all Merkle openings. This
supplies the concrete WHIR reader's initial invariants from the opening.
-/
@[expose] public section
namespace Compact.Portable.NativeExit
open Aeneas Aeneas.Std Result WP RustPilot ReadStore
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1450000
set_option maxRecDepth 2400

theorem recorded_cost (xs : List Event) :
    16 * (xs.flatMap wordsOf).length ≤ (xs.map consumed).sum := by
  induction xs with
  | nil => simp
  | cons e xs ih =>
    rw [List.flatMap_cons,List.length_append,List.map_cons,List.sum_cons]
    cases e <;> simp only [wordsOf,consumed,List.length_cons,List.length_nil] <;> omega

variable {k : Nat} {seed raw root : Bytes} {earlier es : List Event} {first : Log}
  {o : Stage} {basis : Weight} {a c : Cursor}

theorem prefix_bytes (h : Move (WhirTape.cursor k seed raw) c)
    (w : ReaderNonce.Window o.transcript c) :
    ∃ lead : Bytes, raw = lead ++ bytes o.transcript.proof ∧ lead.length = used c := by
  let start := WhirTape.cursor k seed raw
  obtain ⟨lead,front⟩ := h.unread
  have total : raw = start.front ++ start.back.reverse := by
    simp [start,WhirTape.cursor,TapeOod.initial]
  have size : 0 + start.front.length = used c + c.front.length := h.size
  change start.front = lead ++ c.front at front
  have back : c.back = start.back := h.back
  refine ⟨lead,?_,?_⟩
  · rw [total,w.unread,back,front,List.append_assoc]
  · rw [front,List.length_append] at size
    omega

theorem active (limit : raw.length ≤ Usize.max)
    (opened : Opening k seed raw root earlier o basis)
    (firstRead : (TapeOod.opening (shape k).mu).run (WhirTape.cursor k seed raw) = some (root,a))
    (bodyRead : (TapeSchedule.body (shape k)).run a = some ((),c)) :
    WhirFlow.Active raw o.transcript c := by
  obtain ⟨a',c',fa,fb,order,window⟩ := opened.cursor
  have sameA := (Prod.mk.inj (Option.some.inj (fa.symm.trans firstRead))).2
  subst a'
  have sameC := (Prod.mk.inj (Option.some.inj (fb.symm.trans bodyRead))).2
  subst c'
  have step := (front_opening (shape k).mu _ _ _ firstRead).trans (body (shape k) _ _ _ bodyRead)
  obtain ⟨lead,total,usedBytes⟩ := prefix_bytes step window
  have tracked : Tracks o.transcript c := by rw [Tracks,←order]; exact opened.scalars
  have bound : ReaderTranscript.Bounded o.transcript := by
    rw [ReaderTranscript.Bounded,opened.counter,Nat.zero_add,bytes_length]
    exact o.transcript.proof.length_ineq
  have room : Reserve o.transcript := by
    have words := congrArg List.length tracked
    simp only [view,List.length_map] at words
    rw [total,List.length_append,usedBytes] at limit
    rw [Reserve,words]
    exact le_trans (Nat.add_le_add (recorded_cost c.events.reverse) (Nat.le_refl _)) limit
  refine ⟨⟨window,bound,room,tracked⟩,opened.checked,lead,?_,usedBytes⟩
  have save : saved c.events.reverse = pure [] := step.same
  rw [save,opened.paths,←total]
  rfl

theorem prepare (limit : raw.length ≤ Usize.max) (plan : WhirTape.Plan k seed raw root earlier es)
    (kept : represents capture raw first (earlier ++ es))
    (opened : Opening k seed raw root earlier o basis) :
    ∃ p a c, WhirFlow.Prepared k seed raw first p root a c es ∧
      WhirFlow.Active raw o.transcript c := by
  obtain ⟨p,r,a,c,rest,h⟩ := WhirFlow.prepare plan.scan kept
  obtain ⟨a',c',fa,fb,order,_⟩ := opened.cursor
  obtain ⟨sameRoot,sameA⟩ := Prod.mk.inj (Option.some.inj (fa.symm.trans h.opened))
  subst r
  subst a'
  have sameC := (Prod.mk.inj (Option.some.inj (fb.symm.trans h.constraints))).2
  subst c'
  have same := Option.some.inj (plan.scan.symm.trans h.scan)
  rw [order] at same
  have sameRest := List.append_cancel_left same
  subst rest
  exact ⟨p,a,c,h,active limit opened h.opened h.constraints⟩

end Compact.Portable.NativeExit
