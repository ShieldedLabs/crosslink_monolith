module
import all Init.Control.State
import all Init.Control.Option
public import MerkleTape

/-! The translated step consumes the independently specified sibling
    stream, including exact post-state after the first incomplete read. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce ReaderTranscript MerkleFrontier
set_option maxHeartbeats 1100000

private theorem replay_window (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (rs : List Request) (budget : Budget c rs) (acc : List Node) :
    replay rs t acc ⦃ out => Exit t c rs acc out ⦄ := by
  induction rs generalizing t c acc with
  | nil =>
    rw [replay,spec_ok]
    refine ⟨Nat.zero_le _,[],by simp,?_,Progress.zero t c w bound⟩
    simp [readPairs,afterBack,needed]
  | cons r rs ih =>
    cases peer : r.peer with
    | some b =>
      have tail : Budget c rs := by simpa [Budget,needed,peer] using budget
      simp only [replay,peer]
      exact spec_mono (ih t c w bound tail _) (supplied t c r rs acc b peer)
    | none =>
      have need : needed (r::rs) = 32 + needed rs := by simp [needed,peer]
      have ready : BackBudget c 32 := by
        unfold Budget at budget
        unfold BackBudget
        rcases budget with capacity|empty
        · exact .inl (by omega)
        · rw [empty,List.length_nil]
          omega
      obtain ⟨⟨status,u⟩,call,post⟩ := found (sibling_window t c w bound ready)
      simp only [replay,peer,call,bind_ok,uncurry_apply_pair]
      cases status with
      | Err e =>
        obtain ⟨⟨err,untouched,short⟩,stop⟩ := post
        change u = t at untouched
        subst u
        rw [w.unread,List.length_append,List.length_reverse] at short
        rw [spec_ok]
        refine ⟨err,by omega,?_,?_⟩
        · rw [missing_read _ _ _ peer,stop]
          rfl
        · rw [show 32*(c.back.length/32) = 0 by omega]
          exact Progress.zero t c w bound
      | Ok b =>
        obtain ⟨⟨cut,bytesRead,limit,sponge,log,mode⟩,taken,window⟩ := post
        have enough : 32 ≤ c.back.length := by
          have size : 32 ≤ (bytes t.proof).length := by
            unfold TapeCursor.cutBack at cut
            split at cut
            · assumption
            · contradiction
          rw [w.unread,List.length_append,List.length_reverse] at size
          unfold BackBudget at ready
          omega
        have tail : Budget (afterBack c 32) rs := by
          rcases budget with capacity|empty
          · exact .inl (by simp only [afterBack,List.length_drop]; omega)
          · exact .inr empty
        have first : Progress t c 32 u := ⟨window,bytesRead,limit,sponge,log,mode⟩
        exact spec_mono (ih u _ window limit tail _)
          (fetched t u c r rs acc _ peer enough taken first)

private theorem erase_spec {p : Result (Reply Table)} {P : Reply (List Node) → Prop}
    (h : erase p ⦃ P ⦄) : p ⦃ out => P (output out) ⦄ := by
  cases p using Result.cases with
  | ret out => simpa [erase,spec_ok] using h
  | vis => simp [erase] at h
  | div => simp [erase] at h

/-- This theorem applies to unsorted and duplicate input as well. The
    correspondence with FlatProtocol.parents additionally uses sorting. -/
theorem level_window (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (src : Slice Entry) (room : 2*src.val.length ≤ Usize.max)
    (budget : Budget c (scan (nodes src.val))) :
    transcript.Transcript.merkle_level t src ⦃ out =>
      Exit t c (scan (nodes src.val)) [] (output out) ⦄ := by
  have h := replay_window t c w bound _ budget []
  rw [←level_scan t src room] at h
  exact erase_spec h

/-- The actual native slice has no internal delimiter. Its single-window
    behavior remains defined even when the proposed split is inaccurate. -/
def allBack (c : Cursor) : Cursor :=
  {c with front := [], back := c.back ++ c.front.reverse}

theorem allBack_window (t : T) (c : Cursor) (w : Window t c) : Window t (allBack c) :=
  ⟨by simp [allBack,w.unread],w.ready,w.cached⟩

theorem level_single_slice (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (src : Slice Entry) (room : 2*src.val.length ≤ Usize.max) :
    transcript.Transcript.merkle_level t src ⦃ out =>
      Exit t (allBack c) (scan (nodes src.val)) [] (output out) ⦄ :=
  level_window t _ (allBack_window _ _ w) bound src room (.inr rfl)

end Compact.Portable.ReaderMerkle
