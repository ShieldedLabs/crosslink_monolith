module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import FrontOod
public import IntroPlan

/-!
Sequence the concrete translated front calls while preserving capacity,
unread bytes, partial-read rejection, and the full observed log.
The natural byte counts are proof budgets. No additional allocations or
caller-provided lengths are introduced into the verifier.
-/
@[expose] public section
namespace Compact.Portable.FrontReader
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce ReadStore ReaderTranscript
set_option maxHeartbeats 920000
set_option maxRecDepth 1800

abbrev Op := T → Result (Reply Unit)

/-- Equivalent result including the remaining front budget on success.
    Rejection stops execution. Separate single-call theorems describe
    the native state after the first error. -/
def Matches (t : T) (left : Nat) (want : Option (Unit × Cursor)) (out : Reply Unit) : Prop :=
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ want = none
  | .Ok _ => ∃ d, want = some ((),d) ∧ State out.2 d ∧ Kept t out.2 ∧ TapeSchedule.Ready left d

def Law (cost : Nat) (op : Op) (walk : Walk Unit) : Prop :=
  ∀ t c left, State t c → TapeSchedule.Ready (cost+left) c →
    op t ⦃ out => Matches t left (walk.run c) out ⦄

def skip : Op := fun t => ok (.Ok (),t)

theorem skip_law : Law 0 skip (pure ()) := by
  intro t c left s q
  rw [skip,spec_ok]
  exact ⟨c,rfl,s,Kept.refl t,by simpa using q⟩

theorem Law.seq {a b : Nat} {f g : Op} {x y : Walk Unit}
    (first : Law a f x) (second : Law b g y) :
    Law (a+b) (IntroPlan.thenRead f g) (x >>= fun _ => y) := by
  intro t c left s q
  rw [Nat.add_assoc] at q
  obtain ⟨⟨r,u⟩,run,post⟩ := found (first t c (b+left) s q)
  rw [IntroPlan.thenRead,run,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e =>
    obtain ⟨err,stop⟩ := post
    rw [spec_ok]
    exact ⟨err,by simp [stop]⟩
  | Ok x =>
    obtain ⟨d,eq,next,same,room⟩ := post
    apply spec_mono (second u d left next room)
    rintro ⟨(_|e),v⟩ last
    · obtain ⟨z,eq',done,kept,ready⟩ := last
      exact ⟨z,by simp [eq,eq'],done,same.trans kept,ready⟩
    · exact ⟨last.1,by simp [eq,last.2]⟩

def introReader : RustIntro.Reader T TranscriptVerifierError where
  sample_one := openingReader.draw
  values t n := do
    let (r,u) ← transcript.Transcript.next_scalars t n
    match r with
    | .Err e => ok (.Err e,u)
    | .Ok _ => ok (.Ok (),u)

theorem batch (n : Usize) :
    Law (24*n.val) (fun t => introReader.values t n) (readScalars n.val) := by
  intro t c left s q
  have need : TapeSchedule.Ready (24*n.val) c := q.weaken (Nat.le_add_right ..)
  obtain ⟨⟨r,u⟩,run,exit,post⟩ :=
    found (batch_log t c s.window n need s.reserve s.tracks)
  simp only [introReader,run,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e =>
    rw [spec_ok]
    exact ⟨exit.1,exit.2.1⟩
  | Ok v =>
    simp only [BatchExit,listResult] at exit
    obtain ⟨xs,d,_,_,log,same,win,_⟩ := exit
    have progress := TapeSchedule.scalars_step n.val
    have ok := TapeSchedule.proceed progress q same
    obtain ⟨front,back,_⟩ := progress c () d same
    rw [spec_ok]
    refine ⟨d,same,⟨win,?_,post.1,post.2 d same⟩,⟨log.paths,log.counter,log.mode⟩,ok⟩
    have count : u.path_bytes.val = t.path_bytes.val := congrArg (fun n : Usize => n.val) log.counter
    have h := s.count
    unfold Bounded at *
    rw [s.window.unread,List.length_append,List.length_reverse] at h
    simp only [win.unread,List.length_append,List.length_reverse]
    omega

def liftDraw (f : T → Result T) : Op := fun t => do
  let u ← f t
  ok (.Ok (),u)

theorem draw_call (n : Nat) :
    Law 0 (liftDraw (IntroPlan.draws introReader n)) (draw n) := by
  intro t c left s q
  have run : (draw n).run c = some ((), TapeOod.draws n c) := TapeOod.draw_run _ _
  have ready := TapeSchedule.proceed (TapeSchedule.draw_step n) q run
  have loop (v : T) (a : Cursor) (h : State v a) (k : Nat) :
      IntroPlan.draws introReader k v ⦃ u => State u (TapeOod.draws k a) ∧ Kept v u ⦄ := by
    induction k generalizing v a with
    | zero =>
      rw [IntroPlan.draws,spec_ok,TapeOod.draws]
      exact ⟨h,Kept.refl _⟩
    | succ k ih =>
      obtain ⟨⟨x,u⟩,eq,_,next,fixed⟩ := found (sample v a h)
      simp only [IntroPlan.draws,introReader,openingReader,eq,bind_ok,uncurry_apply_pair,TapeOod.draws]
      apply spec_mono (ih u _ next)
      intro z hz
      exact ⟨hz.1,fixed.trans hz.2⟩
  obtain ⟨v,eq,post,kept⟩ := found (loop t c s n)
  rw [liftDraw,eq,bind_ok,spec_ok]
  exact ⟨_,run,post,kept,ready⟩

end Compact.Portable.FrontReader
