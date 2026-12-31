module
public import NativeStorage
public import NativeBack

/-! A checked native opening either matches the independent reader or
    consumes part of its reserved front on an input which must reject. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol RustNonce MerkleFrontier NativePhase
set_option maxHeartbeats 1350000
set_option maxRecDepth 2200

variable {E : Type} {t u : T} {c : Cursor} {root : Root} {tail : Bytes} {left : Nat}
  {v : FlatProtocol.Level} {qs : List Nat} {rows top : List Node} {history : List (List Node)}
  {rs : ReaderPaths.Rows}

theorem Record.frame (rec : Record t u rs v qs rows history) : NativeBack.Frame t u := by
  obtain ⟨z,kept,w⟩ := rec.stored
  obtain ⟨_,_,eq⟩ := w.append
  have scalars : u.read.scalars = z.read.scalars := w.scalars
  have path : u.path_bytes = z.path_bytes := w.counter
  have proof : u.proof = z.proof := w.unread
  refine ⟨w.sponge.trans kept.sponge,?_,w.mode.trans kept.mode,?_,?_⟩
  · rw [scalars,kept.log]
  · rw [path,proof,kept.accounted]
  · change u.read.openings.val = z.read.openings.val ++ _ at eq
    simp [eq,kept.log]

theorem failed (a : At tail left t c) (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (e : TranscriptVerifierError) (h : ReaderOpening.Exit t root v qs (.Err e,u)) :
    Wanted v (rootBytes root) qs c = none := by
  apply reject _ _ _ c nonempty inside
  rintro ⟨raw,hs,rest,ok⟩
  rw [← a.state.window.unread] at ok
  rcases h with ⟨_,⟨_,no⟩ | ⟨_,_,_,_,seen,bad⟩⟩
  · rw [ok] at no
    contradiction
  · have eq := (Prod.mk.inj (Option.some.inj (seen.symm.trans ok))).1
    exact bad (.inr (congrArg (fun p : Sample => p.2.1) eq))

theorem accepted (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) (member : v ∈ levels (shape k))
    (a : At tail left t c) (slot : t.read.openings.val.length + left / 24 + 1 ≤ Usize.max)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (h : ReaderOpening.Exit t root v qs (.Ok rs,u)) :
    NativePhase.Exit (E := E) tail left (c.front.length < left) id
      (Wanted v (rootBytes root) qs c) (.Ok (),u) := by
  obtain ⟨raw,last,hs,seen,good,rec⟩ := h
  have topEq : last = [(0,rootBytes root)] := good.resolve_left (by simp [a.checked])
  subst last
  rw [a.state.window.unread] at seen
  by_cases short : (bytes u.proof).length < c.front.length
  · exact NativeBack.crossed a rec.frame slot short
      (reject _ _ _ _ nonempty inside (shortage _ _ _ _ _ _ _ _ short seen))
  · obtain ⟨d,run,rest⟩ := (observe_exact v qs).recover c c.front _ _ seen
      (Nat.le_of_not_lt short)
    obtain ⟨st,replay⟩ := (observe_exact v qs).lift _ _ _ run
    apply NativeBack.aligned (d := logged d v qs raw) a rec.frame slot rest st.front st.back
      st.sponge st.ground _ _ (accept _ _ _ nonempty inside _ _ _ _ run)
    · simp [logged,st.events,ReadStore.wordsOf]
    · intro enough
      have bound : left ≤ c.front.length := st.front ▸ (show left ≤ d.front.length from enough)
      apply save k lo hi v member _ t u c d raw [(0,rootBytes root)] hs rs tail
        (a.paths bound) rec st
      intro p
      rw [a.state.window.unread,rest,←List.append_assoc,←List.append_assoc]
      exact replay _

end Compact.Portable.ReaderOpening
