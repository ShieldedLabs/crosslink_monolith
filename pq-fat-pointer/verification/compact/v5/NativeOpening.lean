module
public import NonceQueries
public import PhasePlan

/-! Connect the translated opening controller to the native reader.
    The remaining callback is responsible for authenticating the rows. -/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce

abbrev OpeningReader := RustPhase.Reader T TranscriptVerifierError Root PositionLoop.Buffer

def withNativeOpening (r : OpeningReader)
    (positionError : RustGeometry.PositionError → TranscriptVerifierError) : OpeningReader :=
  { r with
    nonce := transcript.Transcript.grind_check
    positions := fun t d n => do
      let (res,u) ← RustGeometry.positions NativePositions.adapter t d n
      match res with
      | .Ok qs => ok (.Ok qs,u)
      | .Err e => ok (.Err (positionError e),u)
    draw_one := fun t => do
      let (_,u) ← transcript.Transcript.sample t
      ok u }

theorem opening_call (r : OpeningReader)
    (positionError : RustGeometry.PositionError → TranscriptVerifierError)
    (t z u : T) (d n w pad : Usize) (qs : PositionLoop.Buffer) (root : Root) (last : Bool)
    (grind : transcript.Transcript.grind_check t 17#u32 = ok (.Ok (),z))
    (positions : RustGeometry.positions NativePositions.adapter z d n = ok (.Ok qs,u)) :
    RustPhase.opening (withNativeOpening r positionError) t root d n w pad last = (do
      let a ← if last then ok u else (withNativeOpening r positionError).draw_one u
      r.«open» a root d qs w pad) := by
  simp only [RustPhase.opening,withNativeOpening,grind,positions,bind_ok,uncurry_apply_pair]

theorem nonce_rejection (r : OpeningReader)
    (positionError : RustGeometry.PositionError → TranscriptVerifierError)
    (t z : T) (d n w pad : Usize) (root : Root) (last : Bool) (e : TranscriptVerifierError)
    (grind : transcript.Transcript.grind_check t 17#u32 = ok (.Err e,z)) :
    RustPhase.opening (withNativeOpening r positionError) t root d n w pad last =
      ok (.Err e,z) := by
  simp only [RustPhase.opening,withNativeOpening,grind,bind_ok,uncurry_apply_pair]


theorem final_draw (r : OpeningReader) (positionError : RustGeometry.PositionError → TranscriptVerifierError)
    (tail : Bytes) (t : T) (c : Cursor) (left : Nat)
    (s : FrontReader.State t c) (ready : TapeSchedule.Ready left c)
    (p : Paths tail t c) (last : Bool) :
    (if last then ok t else (withNativeOpening r positionError).draw_one t) ⦃ u =>
      let d := if last then c else TapeOod.advance c
      FrontReader.State u d ∧ Paths tail u d ∧ TapeSchedule.Ready left d ⦄ := by
  cases last with
  | true =>
    simp only [ite_true, spec_ok]
    exact ⟨s,p,ready⟩
  | false =>
    obtain ⟨⟨x,u⟩,run,step,st,k⟩ := found (FrontReader.sample t c s)
    simp only [Bool.false_eq_true, ite_false,withNativeOpening,run,bind_ok,uncurry_apply_pair,spec_ok]
    refine ⟨st,(draw_one c _ _ step).keep s.window st.window ?_ p,?_⟩
    · exact congrArg (fun xs => xs.val.map opening) k.openings.symm
    · have frame := TapeOod.draws_shape 1 c
      have eq : TapeOod.draws 1 c = TapeOod.advance c := rfl
      rw [eq] at frame
      exact ⟨by rw [frame.1,frame.2.1]; exact ready.budget,
        by rw [frame.1,frame.2.1]; exact ready.fits,rfl⟩

end Compact.Portable.ReadStore
