module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import FrontReader

/-!
Instantiate the extracted commitment controller with translated methods
of the actual transcript. The adapter models the three short Rust method
wrappers, which still require review.
-/
@[expose] public section
namespace Compact.Portable.FrontReader
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce ReadStore ReaderTranscript
set_option maxHeartbeats 1200000

def openingReader : RustRoster.OodReader T TranscriptVerifierError where
  root := transcript.Transcript.next_digest
  draw t := do
    let (_, u) ← transcript.Transcript.sample t
    ok u
  value t := do
    let (r, u) ← transcript.Transcript.next_scalar t
    match r with
    | .Err e => ok (.Err e,u)
    | .Ok _ => ok (.Ok (),u)

theorem draw_loop (t : T) (c : Cursor) (s : State t c) (n : Usize) :
    RustRoster.read_ood_loop openingReader t n ⦃ u =>
      State u (TapeOod.draws n.val c) ∧ Kept t u ⦄ := by
  rw [RustRoster.read_ood_loop]
  split
  · have pos : 0 < n.val := by scalar_tac
    obtain ⟨⟨x,u⟩,eq,_,next,fixed⟩ := found (sample t c s)
    obtain ⟨m,dec,minus⟩ := found (Usize.sub_spec (x := n) (y := 1#usize) (by scalar_tac))
    simp only [openingReader,eq,bind_ok,uncurry_apply_pair,dec]
    apply spec_mono (draw_loop u _ next m)
    intro v h
    have how : n.val = m.val + 1 := by
      change m.val = n.val - 1 ∧ _ at minus
      omega
    rw [how,TapeOod.draws]
    exact ⟨h.1,fixed.trans h.2⟩
  · rw [spec_ok,show n.val = 0 by scalar_tac,TapeOod.draws]
    exact ⟨s,Kept.refl _⟩
termination_by n.val
decreasing_by scalar_decr_tac

def mid (n : Nat) (c : Cursor) := TapeOod.draws n (TapeOod.rootState c)

theorem ready_middle (n : Nat) (c : Cursor) (q : TapeSchedule.Ready 56 c) :
    TapeSchedule.Ready 24 (mid n c) := by
  obtain ⟨front,back,_⟩ := TapeOod.draws_shape n (TapeOod.rootState c)
  have clean := TapeSchedule.draws_clean n (TapeOod.rootState c) q.clean
  unfold mid
  refine ⟨?_,?_,clean⟩
  · rw [front,back]
    simp only [TapeOod.rootState,List.length_drop]
    rcases q.budget with enough|empty
    · exact .inl (by omega)
    · exact .inr empty
  · rw [front,back]
    simp only [TapeOod.rootState,List.length_drop]
    have := q.fits
    omega

def Exit (t : T) (c : Cursor) (n : Nat) (out : Reply Root) : Prop :=
  match out.1 with
  | .Err e =>
    e = .ProofExhausted ∧ c.front.length < 56 ∧
    ((c.front.length < 32 ∧ out.2 = t) ∨
      (32 ≤ c.front.length ∧ ∃ v, State v (mid n c) ∧ Kept t v ∧ Logged v out.2 [] ∧
        bytes out.2.proof = (mid n c).front.drop (8 * ((mid n c).front.length / 8))))
  | .Ok digest =>
    56 ≤ c.front.length ∧ bytes digest.to_slice = c.front.take 32 ∧
    State out.2 (TapeOod.valueState (mid n c)) ∧ Kept t out.2

theorem read (t : T) (c : Cursor) (s : State t c) (q : TapeSchedule.Ready 56 c) (n : Usize) :
    RustRoster.read_ood openingReader t n ⦃ out => Exit t c n.val out ⦄ := by
  obtain ⟨⟨r,u⟩,eq,first⟩ := found (root t c s (q.weaken (by decide)))
  unfold RustRoster.read_ood
  rw [show openingReader.root t = _ from eq,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e =>
    obtain ⟨err,same,short⟩ := first
    rw [spec_ok]
    exact ⟨err,by omega,.inl ⟨short,same⟩⟩
  | Ok d =>
    obtain ⟨beginning,word,next,fixup⟩ := first
    obtain ⟨v,drawn,linked,held⟩ := found (draw_loop u _ next n)
    obtain ⟨⟨last,z⟩,read,finish⟩ := found (value v (mid n.val c) linked (ready_middle _ _ q))
    have size : (mid n.val c).front.length = c.front.length - 32 := by
      unfold mid
      rw [(TapeOod.draws_shape ..).1]
      simp [TapeOod.rootState]
    simp only [drawn,bind_ok]
    cases last with
    | Err e =>
      obtain ⟨err,short,logs,tail⟩ := finish
      simp only [openingReader,read,bind_ok,uncurry_apply_pair,spec_ok]
      exact ⟨err,by omega,.inr ⟨beginning,v,linked,fixup.trans held,logs,tail⟩⟩
    | Ok x =>
      obtain ⟨enough,_,state,saved⟩ := finish
      simp only [openingReader,read,bind_ok,uncurry_apply_pair,spec_ok]
      exact ⟨by omega,word,state,(fixup.trans held).trans saved⟩


/-- Any count of draws, with both truncation boundaries and the opening
    result compared against the independent schedule. -/
theorem Exit.exact {t : T} {c : Cursor} {n : Nat} {out : Reply Root} (ok : Exit t c n out) :
    match out.1 with
    | .Err _ => (TapeOod.opening n).run c = none
    | .Ok d => ∃ z, (TapeOod.opening n).run c = some (bytes d.to_slice,z) ∧
        State out.2 z ∧ Kept t out.2 := by
  rcases out with ⟨(_|_), u⟩
  · obtain ⟨enough,word,post,kept⟩ := ok
    exact ⟨_,by rw [TapeOod.opening_run,ite_eq_left enough,word]; rfl,post,kept⟩
  · rw [TapeOod.opening_run,ite_eq_right (Nat.not_le.mpr ok.2.1)]

def first (iv seed : Root) (p : Slice U8) (n : Usize) (mode : Bool) : Result (Reply Root) := do
  let t ← transcript.Transcript.new p iv seed mode
  RustRoster.read_ood openingReader t n

/-- The initial window and scalar-log capacity follow from construction.
    No assumptions on the proof bytes, both modes, including short inputs. -/
theorem first_exact (g : Shape) (iv seed : Root) (p : Slice U8) (n : Usize) (mode : Bool) :
    first iv seed p n mode ⦃ out =>
      let c := initial g iv seed p
      match out.1 with
      | .Err e => e = .ProofExhausted ∧ (bytes p).length < 56 ∧
          (TapeOod.opening n.val).run c = none
      | .Ok d => 56 ≤ (bytes p).length ∧ ∃ z,
          (TapeOod.opening n.val).run c = some (bytes d.to_slice,z) ∧ State out.2 z ∧
          out.2.read.openings.val = [] ∧ out.2.path_bytes = 0#usize ∧ out.2.checked = mode ⦄ := by
  have need : 56 ≤ frontBytes g := by simp only [frontBytes]; omega
  have len : (initial g iv seed p).front.length = min (frontBytes g) (bytes p).length := by
    simp only [initial,TapeOod.initial,List.length_take]
  unfold first
  apply spec_bind (start g p iv seed mode)
  rintro t ⟨s,q,empty,zero,checked⟩
  apply spec_mono (read t _ s (q.weaken need) n)
  rintro ⟨r,u⟩ h
  have ex := h.exact
  cases r with
  | Err e =>
    obtain ⟨err,short,_⟩ := h
    exact ⟨err,by omega,ex⟩
  | Ok d =>
    obtain ⟨full,_⟩ := h
    obtain ⟨z,step,good,fixed⟩ := ex
    have openings : u.read.openings = t.read.openings := fixed.openings
    exact ⟨by omega,z,step,good,by simpa only [openings] using empty,
      fixed.counter.trans zero,fixed.mode.trans checked⟩

end Compact.Portable.FrontReader
