module
import all TapeBufferReader
import all TapeSchedule
public import WhirEntry

/-! Start with the translated first pass on the original bytes. At its
    first failure the independent reader rejects. On success it provides
    the exact cursor, event stream and root sequence to be consumed when
    the constraint system hands control to the WHIR checker. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript RustNonce WhirHost
set_option maxHeartbeats 1300000

theorem initial (g : Shape) (proof : Slice U8) (iv seed : Root) :
    transcript.Transcript.new proof iv seed true ⦃ t =>
      Active (bytes proof) t (ReaderTranscript.initial g iv seed proof) ⦄ := by
  obtain ⟨t,run,h,_,_,_,checked⟩ := TapeBufferReader.found
    (FrontReader.start g proof iv seed true)
  have paths := ReadStore.Paths.start g iv seed proof true
  rw [run,spec_ok] at paths ⊢
  exact ⟨h,checked,paths⟩

structure Prepared (k : Nat) (seed tail : Bytes) (first : Log)
    (p : Input) (root : Bytes) (b c : Cursor) (es : List Event) : Prop where
  valid : 1 ≤ k ∧ k ≤ 1024
  raw : p.tail = tail
  record : p.first = first
  opened : (TapeOod.opening (shape k).mu).run (WhirTape.cursor k seed tail) = some (root,b)
  constraints : (TapeSchedule.body (shape k)).run b = some ((),c)
  scan : readFrom k seed tail = some (c.events.reverse ++ es)
  stream : Flow p.roots c es p.finish
  tape : Tape (Bound p.roots) (levels (shape k)) root es

theorem prepare {k : Nat} {seed tail : Bytes} {first : Log} {log : List Event}
    (play : readFrom k seed tail = some log)
    (store : ReadStore.represents ReadStore.capture tail first log) :
    ∃ p root b c es, Prepared k seed tail first p root b c es := by
  obtain ⟨valid,d,run,order,empty⟩ := WhirTape.completed play
  obtain ⟨range,_⟩ := ReaderLevel.signer_bounds k valid.1 valid.2
  obtain ⟨root,b,c,roots,h⟩ := WhirTape.trace _ range _ _ rfl run
  have opened := travelOpening (roots := roots) (by rfl) h.opened
  have clean := (TapeSchedule.body_step _ _ _ _ h.constraints).2.2 opened.2
  obtain ⟨es,flow,tape⟩ := h.path.events clean
  subst log
  exact ⟨⟨tail,roots,d,first,store,empty⟩,root,b,c,es,valid,rfl,rfl,
    h.opened,h.constraints,play.trans (congrArg some flow.events),flow,tape⟩

theorem first {A : Type} (error : TranscriptVerifierError → A)
    (geometry : RustGeometry.PositionError → A) (bad : A)
    (n : Usize) (seed : Root) (raw : Slice U8) :
    ReaderOpening.first error geometry bad n seed raw ⦃ out =>
      match out with
      | none => readFrom n.val (rootBytes seed) (bytes raw) = none
      | some log => ∃ p root b c es, Prepared n.val (rootBytes seed) (bytes raw) log p root b c es ⦄ := by
  apply spec_mono (WhirTape.first error geometry bad n seed raw)
  rintro (_|t) seen
  · exact seen.2
  · obtain ⟨_,_,_,_,plan,kept⟩ := seen
    exact prepare plan.scan kept

variable {p : Input} {t : T}

theorem Prepared.ready {k : Nat} {seed tail root : Bytes} {log : Log} {b c : Cursor}
    {es : List Event} (h : Prepared k seed tail log p root b c es) (actual : Active tail t c) :
    Progress p t es := ⟨c,h.raw.symm ▸ actual,h.stream⟩

theorem Progress.finish (complete : Progress p t []) :
    transcript.Transcript.finish t = ok (.Ok p.first) := by
  have eq := Prefix.complete p.first t.read complete.seen
  obtain ⟨c,actual,flow⟩ := complete
  cases flow
  rw [finish_window _ _ actual.state.window, ite_eq_left ⟨p.empty.1,p.empty.2.1⟩,eq]

end Compact.Portable.WhirFlow
