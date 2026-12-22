module
public import ReaderNonceWindow

/-!
The native challenge loop reads the pending one-use challenge before it
requests new squeezes. Counts are machine words. As in the Aeneas vector
model, allocation of the result must be supported by the runtime.
-/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 650000

/-- Repeat the single-sample callback in return order. -/
def sampleCalls : Nat → T → List E → Result (List E × T)
  | 0,t,xs => ok (xs,t)
  | n+1,t,xs => do
    let (x,u) ← transcript.Transcript.sample t
    sampleCalls n u (xs ++ [x])

def sampleList (r : Result (alloc.vec.Vec E × T)) : Result (List E × T) := do
  let (v,t) ← r
  ok (v.val,t)

private def runLoop (t : T) (v : alloc.vec.Vec E) (n : Usize) :
    Result (alloc.vec.Vec E × T) := do
  let (s,s1,i,r,b,w) ← transcript.Transcript.samples_loop t v n
  ok (w,⟨s,s1,i,r,b⟩)

private theorem loop (n : Nat) (t : T) (v : alloc.vec.Vec E) (k : Usize)
    (count : k.val = n) (room : v.val.length + n ≤ Usize.max) :
    sampleList (runLoop t v k) = sampleCalls n t v.val := by
  induction n generalizing t v k with
  | zero =>
    have done : k = 0#usize := UScalar.eq_of_val_eq count
    unfold runLoop
    rw [transcript.Transcript.samples_loop]
    simp [done,sampleList,sampleCalls]
  | succ n ih =>
    have nz : k ≠ 0#usize := by scalar_tac
    obtain ⟨j,sub,eq,_⟩ := found (Usize.sub_spec (by scalar_tac : (1#usize).val ≤ k.val))
    have subVal : j.val = n := by rw [eq,count,show (1#usize).val = 1 by rfl]; omega
    unfold runLoop
    rw [transcript.Transcript.samples_loop]
    simp [sampleList,sampleCalls,nz]
    congr 1
    funext z
    rcases z with ⟨x,u⟩
    obtain ⟨w,push,entries⟩ := found (alloc.vec.Vec.push_spec v x (by omega))
    have next := ih u w j subVal (by rw [entries,List.length_append]; simp; omega)
    simp [push,sub]
    rw [← entries]
    simpa [sampleList,runLoop] using next

/-- No hypotheses on the initial state or machine count. -/
theorem samples_repeat (t : T) (n : Usize) :
    sampleList (transcript.Transcript.samples t n) = sampleCalls n.val t [] :=
  loop n.val t (alloc.vec.Vec.with_capacity E n) n rfl
    (by simp [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new]; scalar_tac)

theorem samples_zero (t : T) :
    transcript.Transcript.samples t 0#usize = ok (alloc.vec.Vec.new E,t) := by
  unfold transcript.Transcript.samples
  dsimp only
  rw [transcript.Transcript.samples_loop]
  simp [alloc.vec.Vec.with_capacity]

/-- Only the sponge may change. The read record includes both scalars
    and the nested vectors of Merkle openings. -/
structure SampleFrame (t u : T) : Prop where
  proof : u.proof = t.proof
  read : u.read = t.read
  paths : u.path_bytes = t.path_bytes
  mode : u.checked = t.checked

private theorem once (t : T) (c : Cursor) (w : Window t c) :
    transcript.Transcript.sample t ⦃ out =>
      SampleFrame t out.2 ∧ out.2.sponge.ground = none ∧
      ∀ e, t.sponge.ground = some e → out.1 = e ⦄ := by
  cases h : t.sponge.ground with
  | some e =>
    rw [sample_cached t e h,spec_ok]
    exact ⟨⟨rfl,rfl,rfl,rfl⟩,rfl,fun _ he => Option.some.inj he⟩
  | none =>
    obtain ⟨⟨r,b⟩,eq,_⟩ := found (squeeze_portable _ _ w.ready)
    rw [sample_fresh t h r b eq,spec_ok]
    exact ⟨⟨rfl,rfl,rfl,rfl⟩,rfl,by simp⟩

/-- The event list is in reverse chronological order. A positive batch
    must consume a pending challenge first and leave no pending challenge. -/
structure Samples (n : Nat) (t : T) (c : Cursor) (xs : List E) (u : T) : Prop where
  length : xs.length = n
  kept : SampleFrame t u
  window : Window u (TapeOod.draws n c)
  events : (TapeOod.draws n c).events = xs.reverse.map (fun x => Event.challenge (scalar x)) ++ c.events
  positive : n ≠ 0 → u.sponge.ground = none ∧ ∀ e, t.sponge.ground = some e → xs.head? = some e

private theorem calls_window (t : T) (c : Cursor) (w : Window t c) (n : Nat) (acc : List E) :
    sampleCalls n t acc ⦃ out =>
      ∃ xs, out.1 = acc ++ xs ∧ Samples n t c xs out.2 ⦄ := by
  induction n generalizing t c acc with
  | zero =>
    rw [sampleCalls,spec_ok]
    exact ⟨[],(List.append_nil _).symm,rfl,⟨rfl,rfl,rfl,rfl⟩,w,rfl,by simp⟩
  | succ n ih =>
    obtain ⟨⟨x,u⟩,eq,frame,clear,first⟩ := found (once t c w)
    have sim := sample_window t c w
    rw [eq,spec_ok] at sim
    obtain ⟨d,run,next,hist⟩ := resume sim
    have adv : (challenge.run c).map Prod.snd = some (TapeOod.advance c) := rfl
    rw [run] at adv
    have id : d = TapeOod.advance c := Option.some.inj adv
    subst d
    rw [sampleCalls,eq,bind_ok]
    apply spec_mono (ih u _ next (acc ++ [x]))
    rintro ⟨ys,v⟩ ⟨xs,res,post⟩
    dsimp only at res clear
    refine ⟨x::xs,by simp [res],by simp [post.length],?_,post.window,?_,?_⟩
    · exact ⟨post.kept.proof.trans frame.proof,post.kept.read.trans frame.read,
        post.kept.paths.trans frame.paths,post.kept.mode.trans frame.mode⟩
    · simp [TapeOod.draws,post.events,← hist]
    · intro _
      refine ⟨?_,fun e he => congrArg some (first e he)⟩
      by_cases zero : n = 0
      · subst n
        have cached := post.window.cached.trans next.cached.symm
        simp [clear] at cached
        exact cached
      · exact (post.positive zero).1

theorem samples_window (t : T) (c : Cursor) (w : Window t c) (n : Usize) :
    transcript.Transcript.samples t n ⦃ out =>
      Samples n.val t c out.1.val out.2 ∧
      (draw n.val).run c = some ((),TapeOod.draws n.val c) ⦄ := by
  have h := calls_window t c w n.val []
  rw [←samples_repeat] at h
  cases eq : transcript.Transcript.samples t n using Result.cases with
  | ret out =>
    rcases out with ⟨xs,u⟩
    simp [eq,sampleList] at h
    exact (spec_ok _).mpr ⟨h,TapeOod.draw_run _ _⟩
  | vis => simp [eq,sampleList] at h
  | div => simp [eq,sampleList] at h

end Compact.Portable.ReaderTranscript
