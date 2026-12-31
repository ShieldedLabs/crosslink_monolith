module
public import NativePhase

/-!
Local constructors for the native Merkle adapter. A physical back read
either leaves the original front intact or leaves a strict deficit. The
latter cannot produce a successful full walk. No hash or arithmetic
agreement is inferred from either constructor.
-/
@[expose] public section
namespace Compact.Portable.NativeBack
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce ReadStore NativePhase
set_option maxHeartbeats 730000

variable {E : Type} {tail : Bytes} {left : Nat} {t u : T} {c d : Cursor}

structure Frame (t u : T) : Prop where
  sponge : u.sponge = t.sponge
  scalars : u.read.scalars = t.read.scalars
  mode : u.checked = t.checked
  balance : t.path_bytes.val + (bytes t.proof).length = u.path_bytes.val + (bytes u.proof).length
  added : u.read.openings.val.length = t.read.openings.val.length + 1

theorem Frame.state (f : Frame t u) (s : FrontReader.State t c)
    (unread : bytes u.proof = d.front ++ d.back.reverse)
    (shrink : (bytes u.proof).length ≤ (bytes t.proof).length)
    (sponge : d.sponge = c.sponge) (ground : d.ground = c.ground)
    (events : d.events.reverse.flatMap wordsOf = c.events.reverse.flatMap wordsOf) :
    FrontReader.State u d := by
  refine ⟨⟨unread,?_,?_⟩,?_,?_,?_⟩
  · rw [f.sponge,sponge]
    exact s.window.ready
  · rw [f.sponge,ground]
    exact s.window.cached
  · unfold Bounded
    rw [← f.balance]
    exact s.count
  · have cap := s.reserve
    unfold Reserve at cap ⊢
    rw [f.scalars]
    omega
  · unfold Tracks
    rw [events]
    simpa only [Tracks,view,f.scalars] using s.tracks

/-- If the back read crossed the split, model the residual slice as
    front only. No reconstruction of the already rejected path is needed. -/
theorem crossed (a : At tail left t c) (f : Frame t u)
    (slot : t.read.openings.val.length + left / 24 + 1 ≤ Usize.max)
    (short : (bytes u.proof).length < c.front.length)
    {want : Option (Unit × Cursor)} (stop : want = none) :
    Exit (E := E) tail left (c.front.length < left) id want (.Ok (),u) := by
  let d : Cursor := { c with front := bytes u.proof, back := [] }
  have deficit : d.front.length < left := short.trans_le a.limit
  have room : (bytes u.proof).length ≤ (bytes t.proof).length := by
    rw [a.state.window.unread,List.length_append]
    omega
  have s : FrontReader.State u d := f.state a.state (by simp [d]) room rfl rfl rfl
  refine ⟨d,⟨s,⟨.inr rfl,?_,a.ready.clean⟩,f.mode.trans a.checked,deficit.le,?_,?_⟩,
    .inr ⟨stop,deficit⟩,fun _ => deficit⟩
  · have cap := a.ready.fits
    change (bytes u.proof).length + 0 ≤ Usize.max
    omega
  · rw [f.added]
    omega
  · exact fun enough => False.elim ((Nat.not_le.mpr deficit) enough)

/-- The ordinary success case only needs event projection equality and
    the saved path relation on sufficient front bytes. -/
theorem aligned (a : At tail left t c) (f : Frame t u)
    (slot : t.read.openings.val.length + left / 24 + 1 ≤ Usize.max)
    (unread : bytes u.proof = c.front ++ d.back.reverse)
    (front : d.front = c.front) (back : d.back.length ≤ c.back.length)
    (sponge : d.sponge = c.sponge) (ground : d.ground = c.ground)
    (events : d.events.reverse.flatMap wordsOf = c.events.reverse.flatMap wordsOf)
    (paths : left ≤ d.front.length → Paths tail u d)
    {want : Option (Unit × Cursor)} (ok : want = some ((),d)) :
    Exit (E := E) tail left (c.front.length < left) id want (.Ok (),u) := by
  have room : (bytes u.proof).length ≤ (bytes t.proof).length := by
    rw [unread,a.state.window.unread,List.length_append,List.length_append,
      List.length_reverse,List.length_reverse]
    omega
  have s : FrontReader.State u d :=
    f.state a.state (by rw [front,unread]) room sponge ground events
  refine ⟨d,⟨s,⟨?_,?_,ground.trans a.ready.clean⟩,f.mode.trans a.checked,
    by rw [front]; exact a.limit,?_,paths⟩,.inl ok,by rw [front]; exact id⟩
  · rw [front]
    rcases a.ready.budget with enough | empty
    · exact .inl enough
    · exact .inr (List.length_eq_zero_iff.mp (by rw [empty,List.length_nil] at back; omega))
  · have cap := a.ready.fits
    rw [front]
    omega
  · rw [f.added]
    omega

/-- Boundary case for any remaining checked continuation. A deficit at
    entry forces an ordinary rejection by its end, even if intermediate
    native operations obtain their inputs from the wrong side of the split. -/
theorem short_rejected {A X : Type} {encode : A → X} {op : PhasePlan.Op T E A}
    {walk : Walk X} (continuation : Check tail left encode op walk)
    (a : At tail left t c) (short : c.front.length < left) :
    op t ⦃ out => ∃ e, out.1 = .Err e ∧ walk.run c = none ⦄ := by
  apply spec_mono (continuation t c 0 (by simpa using a))
  rintro ⟨(_|e),u⟩ h
  · obtain ⟨d,_,_,deficit⟩ := h
    exact False.elim ((Nat.not_lt_zero _) (deficit (by simpa using short)))
  · exact ⟨e,rfl,h⟩

end Compact.Portable.NativeBack
