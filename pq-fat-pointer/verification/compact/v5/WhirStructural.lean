module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import WhirSchedule

/-! Exact structural rejection and success, without a well-formedness
    hypothesis on the supplied proof bytes. The successful outcome
    includes an aligned first-pass log and an indexed WHIR suffix. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript WhirHost
set_option maxHeartbeats 1300000
set_option maxRecDepth 2000

def cursor (k : Nat) (seed tail : Bytes) : Cursor :=
  TapeOod.initial (shape k) (Hash.hash "FS/init" (Hash.domain marker ++ seed)) tail

structure Plan (k : Nat) (seed tail root : Bytes) (earlier events : List Event) : Prop where
  valid : 1 ≤ k ∧ k ≤ 1024
  scan : readFrom k seed tail = some (earlier ++ events)
  before : Starts (shape k) (cursor k seed tail) root earlier
  suffix : Tape Authorized (levels (shape k)) root events

theorem completed {k : Nat} {seed tail : Bytes} {log : List Event}
    (h : readFrom k seed tail = some log) :
    (1 ≤ k ∧ k ≤ 1024) ∧ ∃ d,
      (schedule (shape k)).run (cursor k seed tail) = some ((),d) ∧
      d.events.reverse = log ∧ d.front = [] ∧ d.back = [] ∧ d.ground = none := by
  by_cases valid : 1 ≤ k ∧ k ≤ 1024
  · obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k valid.1 valid.2
    have result : readFrom k seed tail =
        TapeOod.finish ((schedule (shape k)).run (cursor k seed tail)) := by
      simp [readFrom,FlatProtocol.replay,guard,valid.1,valid.2,range.1,range.2,width.2,
        TapeOod.finish,cursor,TapeOod.initial]
    have play := result.symm.trans h
    cases run : (schedule (shape k)).run (cursor k seed tail) with
    | none => simp [run,TapeOod.finish] at play
    | some pair =>
      obtain ⟨_,d⟩ := pair
      refine ⟨valid,d,rfl,?_⟩
      simp [run,TapeOod.finish,guard] at play
      split at play
      · exact ⟨by simpa using play,by assumption⟩
      · simp at play
  · simp [readFrom,FlatProtocol.replay,guard,valid] at h

theorem plan {k : Nat} {seed tail : Bytes} {log : List Event}
    (h : readFrom k seed tail = some log) :
    ∃ root earlier events, log = earlier ++ events ∧ Plan k seed tail root earlier events := by
  obtain ⟨valid,d,run,eq,_⟩ := completed h
  obtain ⟨range,_⟩ := ReaderLevel.signer_bounds k valid.1 valid.2
  obtain ⟨root,earlier,events,order,start,tape⟩ := WhirTape.split _ range _ _ rfl run
  rw [eq] at order
  exact ⟨root,earlier,events,order,valid,h.trans (congrArg some order),start,tape⟩

variable {A : Type}

def Observes (n : Usize) (seed : Root) (raw : Slice U8) (out : Option Log) : Prop :=
  match out with
  | none => NativeSchedule.replay n seed raw = ok none ∧
      readFrom n.val (rootBytes seed) (bytes raw) = none
  | some first => ∃ root earlier events,
      NativeSchedule.replay n seed raw = ok (some (earlier ++ events)) ∧
      Plan n.val (rootBytes seed) (bytes raw) root earlier events ∧
      ReadStore.represents ReadStore.capture (bytes raw) first (earlier ++ events)

theorem first (error : RustNonce.TranscriptVerifierError → A)
    (geometry : RustGeometry.PositionError → A) (bad : A)
    (n : Usize) (seed : Root) (raw : Slice U8) :
    ReaderOpening.first error geometry bad n seed raw ⦃ out => Observes n seed raw out ⦄ := by
  obtain ⟨es,replay,eq⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed raw)
  have read := ReaderOpening.first_checked error geometry bad n seed raw
  rw [replay,spec_ok] at read
  apply spec_mono read
  rintro (_|t) seen
  · change es = none at seen
    exact ⟨replay.trans (congrArg ok seen),eq.symm.trans seen⟩
  · obtain ⟨log,success,kept⟩ := seen
    obtain ⟨root,earlier,events,rfl,h⟩ := plan (eq.symm.trans success)
    exact ⟨root,earlier,events,replay.trans (congrArg ok success),h,kept⟩

end Compact.Portable.WhirTape
