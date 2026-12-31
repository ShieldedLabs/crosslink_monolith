module
import all TapeBufferReader
public import NativeFirst
public import WhirBatch
public import WhirCorrespondence

/-! Compose the actual first-pass theorem and the standalone WHIR suffix.
    The intervening constraints and basis, the split into a structural
    tape, and the remaining native callbacks are explicit premises. -/
@[expose] public section
namespace Compact.Portable.WhirHost
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirDispatch ScalarBridge ReaderNonce ReaderTranscript RustWhirConfig.whir
set_option maxHeartbeats 1600000
set_option maxRecDepth 2000

variable {S Err P D Q W : Type}

/-- No Merkle opening precedes WHIR. Scalar and path projection of
    the first pass determine the initial second-pass read prefix. -/
theorem start (m : Image S Err P D Q W) (s : S) (raw : Bytes) (first : Log)
    (earlier events : List Event)
    (kept : ReadStore.represents ReadStore.capture raw first (earlier ++ events))
    (ready : m.progress s [] [] events)
    (values : (ReadStore.view (m.read s)).scalars = earlier.flatMap ReadStore.wordsOf)
    (paths : (ReadStore.view (m.read s)).openings = [])
    (noPaths : earlier.flatMap ReadStore.metadata = []) :
    At m first s [] [] events := by
  obtain ⟨words,order⟩ := ReadStore.observed kept
  change (ReadStore.view first).scalars = _ at words
  rw [List.flatMap_append,noPaths,List.nil_append] at order
  refine ⟨ready,?_,?_⟩
  · rw [values,words,List.flatMap_append]
  · exact ⟨_,by rw [paths,List.nil_append],order⟩

theorem checked_suffix {A : Type} (error : RustNonce.TranscriptVerifierError → A)
    (geometry : RustGeometry.PositionError → A) (bad : A)
    (n : Usize) (seed : Root) (raw : Slice U8)
    (earlier events : List Event)
    (success : NativeSchedule.replay n seed raw = ok (some (earlier ++ events)))
    (noPaths : earlier.flatMap ReadStore.metadata = [])
    (lo : 1 ≤ n.val) (hi : n.val ≤ 1024)
    (mu lanes : Usize) (hm : mu.val = (shape n.val).mu) (hw : lanes.val = (shape n.val).lanes)
    (r : Driver S Err ScalarBridge.E P D Q W) (m : Image S Err P D Q W) (s : S)
    (claim : ScalarBridge.E) (root : D) (basis : Weight)
    (ready : m.progress s [] [] events)
    (values : (ReadStore.view (m.read s)).scalars = earlier.flatMap ReadStore.wordsOf)
    (paths : (ReadStore.view (m.read s)).openings = [])
    (tape : Tape m.authorized (levels (shape n.val)) (m.digest root) events) :
    ∃ first, ReaderOpening.first error geometry bad n seed raw = ok (some first) ∧
      ReadStore.represents ReadStore.capture (bytes raw) first (earlier ++ events) ∧
      (Reads r m (shape n.val) first → Equations r m (shape n.val) first basis →
       derive_config mu 1#usize ⦃ out => ∃ cfg, out = core.result.Result.Ok cfg ∧
         let exec := Run r s mu lanes claim root cfg
         let spec := (Algebra.whir (shape n.val) (ScalarBridge.scalar claim) basis).run events
         Agrees m first exec spec ∧ recorded m exec ⦃ now =>
           Compact.Portable.Reads (ReadStore.represents ReadStore.capture (bytes raw)) now
             (if Compact.exhausted spec then some (earlier ++ events) else none) ⦄ ⦄) := by
  have read := ReaderOpening.first_checked error geometry bad n seed raw
  rw [success,spec_ok] at read
  obtain ⟨(_|first),call,seen⟩ := TapeBufferReader.found read
  · change some (earlier ++ events) = none at seen
    contradiction
  · obtain ⟨es,eq,kept⟩ := seen
    have same := Option.some.inj eq
    subst es
    refine ⟨first,call,kept,?_⟩
    intro primitives fields
    exact signers _ lo hi hm hw primitives fields claim root tape
      (start m s _ first earlier events kept ready values paths noPaths) _ earlier kept

end Compact.Portable.WhirHost
