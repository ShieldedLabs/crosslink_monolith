module
import all Init.Control.State
import all Init.Control.Option
import all ReaderBatch
public import ReaderBatch
public import ReadCapture

/-!
A digest consumes 32 bytes and records two scalars. Values and nonces
consume 24 bytes for one scalar. A reserve of 16 bytes per recorded
entry therefore accommodates every kind of successful front read.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 720000

def Tracks (t : T) (c : Cursor) : Prop :=
  (view t.read).scalars = c.events.reverse.flatMap wordsOf

def Reserve (t : T) : Prop :=
  16 * t.read.scalars.val.length + (bytes t.proof).length ≤ Usize.max

theorem Reserve.log {t : T} (h : Reserve t) : LogBound t := by
  have pos : 0 < Usize.max := by scalar_tac
  unfold Reserve at h
  unfold LogBound
  omega

theorem Reserve.two {t : T} (h : Reserve t) : TwoFree t := by
  have pos : 16 ≤ Usize.max := by scalar_tac
  unfold Reserve at h
  unfold TwoFree
  omega

theorem init (p : Slice U8) (iv seed : Root) (checked : Bool) (g : Shape) :
    transcript.Transcript.new p iv seed checked ⦃ t =>
      Reserve t ∧ Tracks t (TapeOod.initial g (bytes p)
        (Hash.hash "FS/init" (rootBytes iv ++ rootBytes seed))) ∧
      (view t.read).openings = [] ⦄ := by
  apply spec_mono (start p iv seed checked)
  intro t h
  obtain ⟨hp,_,_,empty,paths,_⟩ := h
  refine ⟨?_,?_,?_⟩
  · simp [Reserve,empty,hp,bytes_length]
  · simp [Tracks,view,TapeOod.initial,empty]
  · simp [view,paths]

private theorem notShort (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem digest_log (t : T) (c : Cursor) (w : Window t c)
    (ready : TapeSchedule.Ready 32 c) (cap : Reserve t) (h : Tracks t c) :
    transcript.Transcript.next_digest t ⦃ out =>
      DigestExit t c out ∧
      match out.1 with
      | .Err _ => out.2 = t
      | .Ok _ => Reserve out.2 ∧ Tracks out.2 (TapeOod.rootState c) ⦄ := by
  apply spec_mono (digest_window t c w ready cap.two)
  rintro ⟨result,u⟩ exit
  refine ⟨exit,?_⟩
  cases result with
  | Err e => exact exit.2.1
  | Ok d =>
    obtain ⟨hr,win,_,_,_,_,_,lo,hi,halves,stored⟩ := exit
    have fit : 32 ≤ c.front.length := by
      by_contra short
      simp [readRoot,takeFront,guard,short,notShort] at hr
    have root : bytes d.to_slice = c.front.take 32 := by
      simp [readRoot,takeFront,guard,fit] at hr
      exact hr.1.symm
    constructor
    · unfold Reserve at *
      rw [w.unread,List.length_append,List.length_reverse] at cap
      simp only [stored,win.unread,TapeOod.rootState,List.length_append,
        List.length_reverse,List.length_drop,List.length_cons,List.length_nil]
      omega
    · rw [root] at halves
      simp only [Tracks,view] at h ⊢
      simp only [TapeOod.rootState,stored,List.map_append,List.map_cons,List.map_nil,
        List.reverse_cons,List.flatMap_append,List.flatMap_cons,List.flatMap_nil,
        wordsOf,← halves,List.append_nil]
      rw [h]
      rfl

private theorem walked (n i : Nat) (c d : Cursor)
    (ok : (ReaderTranscript.walk i n).run c = some ((),d)) :
    d.front.length + 24*n = c.front.length ∧ d.back = c.back := by
  induction n generalizing i c with
  | zero =>
    simp [ReaderTranscript.walk] at ok
    subst d
    simp
  | succ n ih =>
    rw [ReaderTranscript.walk_step] at ok
    by_cases fit : 24 ≤ c.front.length
    · have first : readScalar.run c = some ((),TapeOod.valueState c) := by
        simp [readScalar,takeFront,guard,fit,TapeOod.valueState]
      rw [first,Option.bind_some] at ok
      obtain ⟨next,back⟩ := ih (i+1) _ ok
      simp only [TapeOod.valueState,List.length_drop] at next back
      exact ⟨by omega,back⟩
    · simp [readScalar,takeFront,guard,fit,notShort] at ok

private theorem read_size (n : Nat) (c d : Cursor)
    (ok : (readScalars n).run c = some ((),d)) :
    d.front.length + 24*n = c.front.length ∧ d.back = c.back := by
  apply walked n 0
  simpa only [readScalars,ReaderTranscript.walk,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using ok

theorem batch_log (t : T) (c : Cursor) (w : Window t c)
    (n : Usize) (ready : TapeSchedule.Ready (24*n.val) c) (cap : Reserve t) (h : Tracks t c) :
    transcript.Transcript.next_scalars t n ⦃ out =>
      BatchExit t c n.val [] ((readScalars n.val).run c) (listResult out) ∧
      match out.1 with
      | .Err _ => True
      | .Ok _ => Reserve out.2 ∧ ∀ d, (readScalars n.val).run c = some ((),d) → Tracks out.2 d ⦄ := by
  apply spec_mono (scalars_window t c w cap.log n ready)
  rintro ⟨result,u⟩ exit
  refine ⟨exit,?_⟩
  cases result with
  | Err e => trivial
  | Ok v =>
    simp only [BatchExit,listResult] at exit
    obtain ⟨xs,d,count,_,log,run,win,_,events⟩ := exit
    obtain ⟨front,back⟩ := read_size _ _ _ run
    constructor
    · unfold Reserve at *
      rw [w.unread,List.length_append,List.length_reverse] at cap
      simp only [log.entries,win.unread,List.length_append,List.length_reverse,count]
      rw [back]
      omega
    · intro e he
      rw [run] at he
      have eq := (Prod.mk.inj (Option.some.inj he)).2
      subst e
      simp only [Tracks,view] at h ⊢
      simp only [events,log.entries,List.reverse_append,List.map_reverse,
        List.reverse_reverse,List.flatMap_append,List.map_append,h]
      have flat (xs : List ReaderNonce.E) :
          xs.flatMap (fun a => [scalar a]) = xs.map scalar := by
        induction xs <;> simp_all only [List.flatMap_cons,List.flatMap_nil,List.map_nil,
          List.map_cons,List.cons_append,List.nil_append]
      simp [List.flatMap_map,wordsOf,flat]


/-- The cached and fresh challenge branches both leave the native log intact. -/
theorem sample_log (t : T) (c : Cursor) (w : Window t c)
    (cap : Reserve t) (h : Tracks t c) :
    transcript.Transcript.sample t ⦃ out =>
      ∃ d, challenge.run c = some (scalar out.1,d) ∧ Window out.2 d ∧
        out.2.read = t.read ∧ Reserve out.2 ∧ Tracks out.2 d ⦄ := by
  obtain ⟨⟨x,u⟩,run,rel⟩ := found (sample_window t c w)
  rw [run,spec_ok]
  obtain ⟨d,step,next,es⟩ := ReaderNonce.resume rel
  have same : u.read = t.read ∧ u.proof = t.proof := by
    cases h0 : t.sponge.ground with
    | some e =>
      rw [sample_cached t e h0] at run
      have eq := congrArg Prod.snd (Result.ok_injective run)
      rw [← show _ = u from eq]
      exact ⟨rfl,rfl⟩
    | none =>
      obtain ⟨⟨r,b⟩,eq,_⟩ := found (TapeBuffer.squeeze_portable _ _ w.ready)
      rw [sample_fresh t h0 r b eq] at run
      have eq := congrArg Prod.snd (Result.ok_injective run)
      rw [← show _ = u from eq]
      exact ⟨rfl,rfl⟩
  refine ⟨d,step,next,same.1,?_,?_⟩
  · simpa only [Reserve,same.1,same.2] using cap
  · simp only [Tracks,same.1,← es,List.reverse_cons,List.flatMap_append,
      List.flatMap_cons,List.flatMap_nil,wordsOf,List.append_nil]
    exact h

/-- The scalar stored for an accepted nonce represents its low word.
    The two zero high limbs also consume 16 proof bytes. -/
theorem nonce_log (t : T) (c : Cursor) (w : Window t c)
    (ready : TapeSchedule.Ready 24 c) (cap : Reserve t) (h : Tracks t c)
    (checked : t.checked = true) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      match out.1 with
      | .Err _ => grind.run c = none
      | .Ok _ => ∃ d, grind.run c = some ((),d) ∧ Window out.2 d ∧
          out.2.read.openings = t.read.openings ∧ Reserve out.2 ∧ Tracks out.2 d ⦄ := by
  obtain ⟨⟨result,u⟩,run,exit⟩ :=
    found (grind_exact t c.sponge w.ready (w.clear ready) cap.log.room 17#u32)
  have rel := checked17_window t c w ready cap.log.room checked
  rw [run,spec_ok] at rel ⊢
  cases result with
  | Err e =>
    change PhysicalTape.Related (none : Option (Unit × PhysicalTape.State))
      (joinResult (grind.run c)) at rel
    simpa [PhysicalTape.Related,joinResult] using rel
  | Ok y =>
    obtain ⟨d,step,next,es⟩ := ReaderNonce.resume rel
    refine ⟨d,step,next,?_⟩
    have nz : 17#u32 ≠ 0#u32 := by decide
    simp only [GrindExit,nz,ite_false] at exit
    rcases exit with ⟨_,_,_,_,bad⟩ | ⟨x,rest,v,_,len,shape,suffix,entries,exit⟩
    · cases bad
    split at exit
    · rename_i narrow
      obtain ⟨a,b,r,_,_,out,_⟩ := exit
      have un : u = withSponge (record t rest v) b (some (mixed (rootBytes r))) :=
        congrArg Prod.snd out
      have first : x.1.val = low 8 (bytes t.proof) :=
        congrArg (fun a : TapeScalar.Limbs => a.1) shape
      have word : scalar (fieldOf x) = low 8 (bytes t.proof) := by
        simp [scalar,ReaderNonce.limbs,fieldOf,TapeDigest.triple,TapeScalar.pack,
          narrow.1,narrow.2,first]
      subst u
      refine ⟨rfl,?_,?_⟩
      · change 16 * v.val.length + (bytes rest).length ≤ Usize.max
        unfold Reserve at cap
        simp only [suffix,entries,List.length_append,List.length_cons,List.length_nil,
          List.length_drop]
        omega
      · simp only [Tracks,view] at h ⊢
        simp only [record,withSponge,entries,List.map_append,List.map_cons,List.map_nil,
          ← es,List.reverse_cons,List.flatMap_append,List.flatMap_cons,List.flatMap_nil,
          wordsOf,List.append_nil,h,word]
    · cases exit

end Compact.Portable.ReadStore
