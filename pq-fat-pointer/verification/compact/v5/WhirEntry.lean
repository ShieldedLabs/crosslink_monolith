module
import all TapeBufferReader
public import WhirStructural

/-! Eliminate the manual event split and the host's free authorization
    predicate. Coverage includes first-pass rejection. Equation success
    still depends on the program state, field and primitive contracts. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirHost WhirDispatch ScalarBridge ReaderNonce ReaderTranscript RustWhirConfig.whir
set_option maxHeartbeats 1500000
set_option maxRecDepth 2100

variable {A S Err P D Q W : Type}

theorem reject_iff (error : RustNonce.TranscriptVerifierError → A)
    (geometry : RustGeometry.PositionError → A) (bad : A)
    (n : Usize) (seed : Root) (raw : Slice U8) :
    ReaderOpening.first error geometry bad n seed raw = ok none ↔
    readFrom n.val (rootBytes seed) (bytes raw) = none := by
  obtain ⟨(_|t),run,seen⟩ := TapeBufferReader.found (first error geometry bad n seed raw)
  · simp [run,seen.2]
  · obtain ⟨root,earlier,events,_,accepted,_⟩ := seen
    simp [run,accepted.scan]

def image (m : Image S Err P D Q W) : Image S Err P D Q W :=
  { m with authorized := Authorized }

theorem checked (error : RustNonce.TranscriptVerifierError → A)
    (geometry : RustGeometry.PositionError → A) (bad : A)
    (n : Usize) (seed : Root) (raw : Slice U8) (t : Log)
    (pass : ReaderOpening.first error geometry bad n seed raw = ok (some t)) :
    ∃ root earlier events,
      Plan n.val (rootBytes seed) (bytes raw) root earlier events ∧
      ReadStore.represents ReadStore.capture (bytes raw) t (earlier ++ events) ∧
      ∀ (mu lanes : Usize), mu.val = (shape n.val).mu → lanes.val = (shape n.val).lanes →
      ∀ (r : Driver S Err ScalarBridge.E P D Q W) (m : Image S Err P D Q W) (s : S)
        (claim : ScalarBridge.E) (digest : D) (basis : Weight),
      m.digest digest = root → m.progress s [] [] events →
      (ReadStore.view (m.read s)).scalars = earlier.flatMap ReadStore.wordsOf →
      (ReadStore.view (m.read s)).openings = [] →
      WhirHost.Reads r (image m) (shape n.val) t →
      Equations r (image m) (shape n.val) t basis →
      derive_config mu 1#usize ⦃ out => ∃ cfg, out = core.result.Result.Ok cfg ∧
        let exec := Run r s mu lanes claim digest cfg
        let spec := (Algebra.whir (shape n.val) (ScalarBridge.scalar claim) basis).run events
        Agrees (image m) t exec spec ∧ recorded m exec ⦃ now =>
          Compact.Portable.Reads (ReadStore.represents ReadStore.capture (bytes raw)) now
            (if Compact.exhausted spec then some (earlier ++ events) else none) ⦄ ⦄ := by
  have read := first error geometry bad n seed raw
  rw [pass,spec_ok] at read
  obtain ⟨root,earlier,events,_,plan,kept⟩ := read
  refine ⟨root,earlier,events,plan,kept,?_⟩
  intro mu lanes hm hw r m s claim digest basis root_eq ready values paths callbacks equations
  have tape : Tape (image m).authorized (levels (shape n.val)) ((image m).digest digest) events := by
    rw [show (image m).digest digest = root from root_eq]
    exact plan.suffix
  exact WhirHost.signers _ plan.valid.1 plan.valid.2 hm hw callbacks equations claim digest tape
    (WhirHost.start (image m) s _ t earlier events kept ready values paths plan.before.noPaths)
    _ earlier kept

end Compact.Portable.WhirTape
