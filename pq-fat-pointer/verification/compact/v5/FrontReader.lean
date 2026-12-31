module
import all Init.Control.State
import all Init.Control.Option
import all ReaderBatch
import all TapeSchedule
public import ReadLogs

/-!
Run the front callbacks against the translated native transcript. Its logs
are real Rust vectors. The cursor and event sequence occur only in proofs.
Keep the path counter, opening log and mode across every successful call.
-/
@[expose] public section
namespace Compact.Portable.FrontReader
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce ReadStore ReaderTranscript
set_option maxHeartbeats 880000

structure State (t : T) (c : Cursor) : Prop where
  window : Window t c
  count : Bounded t
  reserve : Reserve t
  tracks : Tracks t c

structure Kept (t u : T) : Prop where
  openings : u.read.openings = t.read.openings
  counter : u.path_bytes = t.path_bytes
  mode : u.checked = t.checked

theorem Kept.refl (t : T) : Kept t t := ⟨rfl,rfl,rfl⟩

theorem Kept.trans {t u v : T} (a : Kept t u) (b : Kept u v) : Kept t v :=
  ⟨b.openings.trans a.openings, b.counter.trans a.counter, b.mode.trans a.mode⟩

theorem start (g : Shape) (p : Slice U8) (iv seed : Root) (mode : Bool) :
    transcript.Transcript.new p iv seed mode ⦃ t =>
      State t (initial g iv seed p) ∧ TapeSchedule.Ready (frontBytes g) (initial g iv seed p) ∧
      t.read.openings.val = [] ∧ t.path_bytes = 0#usize ∧ t.checked = mode ⦄ := by
  obtain ⟨t,run,started,w,ready,count⟩ := found (initial_window g p iv seed mode)
  have h := ReadStore.init p iv seed mode g
  rw [run,spec_ok] at h ⊢
  obtain ⟨_,checked,zero,_,empty,_⟩ := started
  exact ⟨⟨w,count,h.1,h.2.1⟩,ready,empty,zero,checked⟩

theorem sample (t : T) (c : Cursor) (s : State t c) :
    transcript.Transcript.sample t ⦃ out =>
      challenge.run c = some (scalar out.1,TapeOod.advance c) ∧
      State out.2 (TapeOod.advance c) ∧ Kept t out.2 ⦄ := by
  obtain ⟨⟨x,u⟩,run,d,step,win,unchanged,cap,track⟩ :=
    found (sample_log t c s.window s.reserve s.tracks)
  rw [run,spec_ok]
  have h : TapeOod.advance c = d := by
    exact congrArg Prod.snd (Option.some.inj step)
  subst d
  have same : u.path_bytes = t.path_bytes ∧ u.checked = t.checked ∧ u.proof = t.proof := by
    cases h0 : t.sponge.ground with
    | some e =>
      rw [sample_cached t e h0] at run
      have eq := congrArg Prod.snd (Result.ok_injective run)
      rw [← show _ = u from eq]
      exact ⟨rfl,rfl,rfl⟩
    | none =>
      obtain ⟨⟨r,b⟩,eq,_⟩ := found (TapeBuffer.squeeze_portable _ _ s.window.ready)
      rw [sample_fresh t h0 r b eq] at run
      have det := congrArg Prod.snd (Result.ok_injective run)
      rw [← show _ = u from det]
      exact ⟨rfl,rfl,rfl⟩
  exact ⟨step,⟨win,by simpa only [Bounded,same.1,same.2.2] using s.count,cap,track⟩,
    ⟨congrArg transcript.Read.openings unchanged,same.1,same.2.1⟩⟩

theorem root (t : T) (c : Cursor) (s : State t c) (q : TapeSchedule.Ready 32 c) :
    transcript.Transcript.next_digest t ⦃ out =>
      match out.1 with
      | .Err e => e = .ProofExhausted ∧ out.2 = t ∧ c.front.length < 32
      | .Ok d => 32 ≤ c.front.length ∧ bytes d.to_slice = c.front.take 32 ∧
          State out.2 (TapeOod.rootState c) ∧ Kept t out.2 ⦄ := by
  apply spec_mono (digest_log t c s.window q s.reserve s.tracks)
  rintro ⟨result,u⟩ ⟨exit,log⟩
  have failed : (failure : Walk Unit).run c = none := rfl
  cases result with
  | Err e =>
    obtain ⟨err,eq,stop⟩ := exit
    refine ⟨err,eq,?_⟩
    by_contra! enough
    simp [readRoot,takeFront,guard,enough] at stop
  | Ok d =>
    obtain ⟨run,w,mode,counter,paths,_,limited,_⟩ := exit
    have enough : 32 ≤ c.front.length := by
      by_contra short
      simp [readRoot,takeFront,guard,short,failed] at run
    simp [readRoot,takeFront,guard,enough] at run
    exact ⟨enough,run.1.symm,⟨w,limited s.count,log.1,log.2⟩,⟨paths,counter,mode⟩⟩


theorem value (t : T) (c : Cursor) (s : State t c) (q : TapeSchedule.Ready 24 c) :
    transcript.Transcript.next_scalar t ⦃ out =>
      match out.1 with
      | .Err e => e = .ProofExhausted ∧ c.front.length < 24 ∧ Logged t out.2 [] ∧
          bytes out.2.proof = c.front.drop (8 * (c.front.length / 8))
      | .Ok x => 24 ≤ c.front.length ∧ scalar x = low 24 (c.front.take 24) ∧
          State out.2 (TapeOod.valueState c) ∧ Kept t out.2 ⦄ := by
  obtain ⟨⟨result,u⟩,run,exit⟩ := found
    (ReaderTranscript.one t c.sponge s.window.ready (s.window.clear q) s.reserve.log)
  have rel := value_window t c s.window q s.reserve.log.room
  rw [run,spec_ok] at rel ⊢
  cases result with
  | Err e =>
    obtain ⟨eq,log,short,tail⟩ := exit
    rw [s.window.unread,List.length_append,List.length_reverse] at short
    have back : c.back = [] := q.budget.resolve_left (by omega)
    refine ⟨eq,by omega,log,?_⟩
    simpa [s.window.unread,back] using tail
  | Ok x =>
    obtain ⟨log,_⟩ := exit
    obtain ⟨d,step,w,es⟩ := ReaderNonce.resume rel
    have enough : 24 ≤ c.front.length := by
      by_contra short
      have failed : (failure : Walk Unit).run c = none := rfl
      simp [readScalar,takeFront,guard,short,failed] at step
    have v : d = TapeOod.valueState c := by
      simpa [readScalar,takeFront,guard,enough,TapeOod.valueState] using
        (congrArg (Option.map Prod.snd) step.symm)
    subst d
    have same : scalar x = low 24 (c.front.take 24) :=
      Event.value.inj (List.cons.inj es).1
    refine ⟨enough,same,⟨w,?_,?_,?_⟩,⟨log.paths,log.counter,log.mode⟩⟩
    · have cap := s.count
      unfold Bounded at *
      rw [s.window.unread,List.length_append,List.length_reverse] at cap
      have count : u.path_bytes.val = t.path_bytes.val := congrArg (fun n : Usize => n.val) log.counter
      simp only [w.unread,TapeOod.valueState,List.length_append,
        List.length_reverse,List.length_drop]
      omega
    · have cap := s.reserve
      unfold Reserve at *
      rw [s.window.unread,List.length_append,List.length_reverse] at cap
      simp only [log.entries,w.unread,TapeOod.valueState,List.length_append,
        List.length_reverse,List.length_drop,List.length_cons,List.length_nil]
      omega
    · have h := s.tracks
      simp only [Tracks,view] at h ⊢
      simp only [log.entries,List.map_append,List.map_cons,List.map_nil,
        ← es,List.reverse_cons,List.flatMap_append,List.flatMap_cons,List.flatMap_nil,
        wordsOf,List.append_nil,h]

end Compact.Portable.FrontReader
