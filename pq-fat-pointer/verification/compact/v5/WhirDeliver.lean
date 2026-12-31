module
import all TapeBufferReader
public import WhirCells

/-! Deliver every supported opening of the already completed stream.
    An empty back read, a computed root mismatch, or a successful read
    crossing the split contradicts the original split-cursor success. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol MerkleFrontier
open ReaderNonce ReaderTranscript ReaderOpening RustNonce
set_option maxHeartbeats 1600000
set_option maxRecDepth 2100

variable {v : FlatProtocol.Level} {t u : T} {tail : Bytes} {c d : Cursor}
    {root : Root} {qs : List Nat} {ys : List Bytes}

private theorem delivered (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (member : v ∈ levels (shape k)) (a : Active tail t c)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (run : Wanted v (rootBytes root) qs c = some ((),d))
    (event : d.events = .opening v qs ys :: c.events)
    (rs : ReaderPaths.Rows) (h : Exit t root v qs (.Ok rs,u)) :
    Active tail u d ∧ List.Forall₂ (WhirBatch.Cell v) rs.val ys := by
  obtain ⟨raw,last,hs,seen,good,rec⟩ := h
  have topEq : last = [(0,rootBytes root)] := good.resolve_left (by simp [a.checked])
  subst last
  rw [a.state.window.unread] at seen
  have enough : c.front.length ≤ (bytes u.proof).length := by
    apply Nat.le_of_not_lt
    intro short
    have no : Wanted v (rootBytes root) qs c = none := reject _ _ _ _ nonempty inside (shortage _ _ _ _ _ _ _ _ short seen)
    rw [run] at no
    contradiction
  obtain ⟨e,played,rest⟩ := (observe_exact v qs).recover c c.front _ _ seen enough
  obtain ⟨st,replay⟩ := (observe_exact v qs).lift _ _ _ played
  have okay := accept _ _ _ nonempty inside _ _ _ _ played
  have eq := (Prod.mk.inj (Option.some.inj (run.symm.trans okay))).2
  subst d
  have answer : qs.map (pick raw) = ys := by
    have ev : Event.opening v qs (qs.map (pick raw)) = .opening v qs ys :=
      (List.cons.inj event).1
    exact (Event.opening.inj ev).2.2
  rw [←answer]
  refine ⟨⟨?_,rec.frame.mode.trans a.checked,?_⟩,cells rec⟩
  · apply rec.frame.state (d := ReaderOpening.logged e v qs raw) a.state _ _ st.sponge st.ground
    · simp [ReaderOpening.logged,st.events,ReadStore.wordsOf]
    · simpa only [ReaderOpening.logged,st.front] using rest
    · rw [rest,a.state.window.unread,List.length_append,List.length_append,
        List.length_reverse,List.length_reverse]
      exact Nat.add_le_add_left st.back _
  · apply save k lo hi v member _ t u c e raw [(0,rootBytes root)] hs rs tail a.paths rec st
    intro p
    rw [a.state.window.unread,rest,←List.append_assoc,←List.append_assoc]
    exact replay _

theorem deliver (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (member : v ∈ levels (shape k)) (a : Active tail t c)
    (room : t.read.openings.val.length < Usize.max)
    (depth words leaf : Usize) (hd : depth.val = v.depth)
    (length : words.val = v.words) (pad : leaf.val = ReadStore.width v)
    (queries : Slice U64) (source : ReaderLeaves.keys queries.val = qs)
    (count : qs.length = v.count) (inside : ∀ i ∈ qs, i < 2^v.depth)
    (run : Wanted v (rootBytes root) qs c = some ((),d))
    (event : d.events = .opening v qs ys :: c.events) :
    ∃ rs u, transcript.Transcript.merkle t root depth queries words leaf = ok (.Ok rs,u) ∧
      Active tail u d ∧ List.Forall₂ (WhirBatch.Cell v) rs.val ys := by
  have positive := (PositionRoute.level_bounds _ (ReaderLevel.signer_bounds k lo hi).1.2
    _ member).2.2.1
  have nonempty : qs ≠ [] := by intro eq; simp [eq] at count; omega
  obtain ⟨⟨(_|err),u⟩,call,h⟩ := TapeBufferReader.found
    (ReaderOpening.native k lo hi v member t a.state.count room root depth words leaf hd
      length pad queries qs source count inside)
  · exact ⟨_,u,call,delivered k lo hi member a nonempty inside run event _ h⟩
  · exfalso
    have no : Wanted v (rootBytes root) qs c = none := by
      apply reject _ _ _ c nonempty inside
      rintro ⟨raw,hs,rest,ok⟩
      rw [← a.state.window.unread] at ok
      rcases h with ⟨_,⟨_,no⟩ | ⟨_,_,_,_,seen,bad⟩⟩
      · rw [ok] at no
        contradiction
      · have eq := (Prod.mk.inj (Option.some.inj (seen.symm.trans ok))).1
        exact bad (.inr (congrArg (fun p : Sample => p.2.1) eq))
    rw [run] at no
    contradiction

end Compact.Portable.WhirFlow

namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript RustNonce WhirReads WhirBatch
set_option maxHeartbeats 1250000

theorem merkle (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    {p : Input} {t : T} {es : List Event} (v : FlatProtocol.Level)
    (member : v ∈ levels (shape k)) (root : Root) (q : Query)
    (h : Progress p t (.opening v q.indices q.rows :: es))
    (bound : Bound p.roots (rootBytes root) v q)
    (depth words leaf : Usize) (hd : depth.val = v.depth)
    (length : words.val = v.words) (pad : leaf.val = ReadStore.width v)
    (qs : Indices) (source : indices qs = q.indices) :
    ∃ rs u, transcript.Transcript.merkle t root depth qs.deref words leaf = ok (.Ok rs,u) ∧
      Opened v rs q ∧ Progress p u es := by
  have room := h.room
  obtain ⟨c,a,flow⟩ := h
  obtain ⟨key,_,_,cap⟩ := bound
  cases flow with
  | @cons _ d _ _ _ head tail =>
    cases head with
    | rows _ read logged =>
      rw [key] at read
      obtain ⟨rs,u,call,next,same⟩ := deliver (d := d) (root := root) k lo hi member a room
        depth words leaf hd length pad qs.deref
        (by rw [alloc.vec.Vec.deref,Slice.from_val]; exact source) cap.queries cap.bounded read logged
      exact ⟨rs,u,call,⟨cap.rows,same⟩,d,next,tail⟩

end Compact.Portable.WhirFlow
