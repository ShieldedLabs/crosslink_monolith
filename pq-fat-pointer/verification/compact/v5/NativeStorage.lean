module
import all Init.Control.State
import all Init.Control.Option
public import NativeOutcome
public import ReadMove

/-! Exactly the native saved openings are recovered by replaying the
    shared back suffix after restoring all prior front reads. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 1250000

theorem extracted (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (qs : List Nat) (rows top : List Node) (history : List (List Node))
    (before after : Bytes) (sizes : ∀ r ∈ rows, r.2.length = 8*v.words)
    (seen : (observe v qs).run before = some ((rows,top,history),after)) :
    (ReadStore.extract v qs).run before =
      some (paths v.words (ReadStore.width v) rows history qs,after) := by
  rw [observe_run] at seen
  change ((do let rs ← ReaderLeaves.pull v.words (positions qs)
              let (_,hs) ← visit ReaderMerkle.back parentHash v.depth
                (rs.map (leafHash v.words (ReadStore.width v)))
              pure (paths v.words (ReadStore.width v) rs hs qs)) :
    ReaderMerkle.Pull (List MerkleFrontier.Path)).run before = _
  cases eq : (ReaderLeaves.pull v.words (positions qs)).run before with
  | none => rw [eq] at seen; contradiction
  | some pair =>
    obtain ⟨rs,middle⟩ := pair
    rw [eq,Option.bind_some] at seen
    cases walk : (visit ReaderMerkle.back parentHash v.depth (leafImages v rs)).run middle with
    | none => rw [walk] at seen; contradiction
    | some trace =>
      obtain ⟨⟨last,levels⟩,tail⟩ := trace
      simp only [walk,Option.map_some,Option.some.injEq,Prod.mk.injEq] at seen
      obtain ⟨⟨rfl,rfl,rfl⟩,rfl⟩ := seen
      simp [eq]
      rw [leafHashes _ _ _ _ (width_eq _ v member) (width_fit k lo hi v member) sizes]
      unfold leafImages at walk
      rw [walk]
      exact ⟨last,levels,rfl,rfl⟩

theorem openings {t u : T} {v : FlatProtocol.Level} {qs : List Nat}
    {rows : List Node} {history : List (List Node)} {rs : ReaderPaths.Rows}
    (rec : Record t u rs v qs rows history) :
    (ReadStore.view u.read).openings = (ReadStore.view t.read).openings ++
      [paths v.words (ReadStore.width v) rows history qs] := by
  obtain ⟨z,kept,write⟩ := rec.stored
  obtain ⟨ps,seen,eq⟩ := write.append
  change u.read.openings.val = z.read.openings.val ++ [ps] at eq
  rw [kept.log] at eq
  change ReadStore.opening ps = _ at seen
  simp only [ReadStore.view,eq,List.map_append,List.map_cons,List.map_nil,seen]

theorem save (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (qs : List Nat)
    (t u : T) (c d : Cursor) (rows top : List Node) (history : List (List Node))
    (rs : ReaderPaths.Rows) (tail : Bytes) (prior : ReadStore.Paths tail t c)
    (rec : Record t u rs v qs rows history) (st : Stable c d)
    (replay : ∀ lead : Bytes, (observe v qs).run (lead ++ bytes t.proof) =
      some ((rows,top,history),lead ++ bytes u.proof)) :
    ReadStore.Paths tail u (logged d v qs rows) := by
  obtain ⟨lead,read,size⟩ := prior
  have same := extracted k lo hi v member qs rows top history _ _ rec.sizes (replay lead)
  have eventEq : event v (ReadStore.width v)
      (paths v.words (ReadStore.width v) rows history qs) =
      .opening v qs (qs.map (pick rows)) := by
    rw [event,order,recovered _ _ _ _ _ rec.order rec.sizes]
  refine ⟨lead,?_,?_⟩
  · simp only [logged,st.events,List.reverse_cons,ReadStore.saved_append]
    rw [openings rec]
    simp [read,ReadStore.saved,same,guard,eventEq]
  · simpa [ReadStore.used,logged,st.events,ReadStore.consumed] using size

end Compact.Portable.ReaderOpening
