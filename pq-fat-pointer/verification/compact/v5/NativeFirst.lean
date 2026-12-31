module
public import NativeAuthenticated
public import NativeDomain

/-! The checked native first pass with the actual v5 IV code. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript RustNonce NativeHandoff
open FlatSpec FlatProtocol

variable {E : Type}

def first (error : TranscriptVerifierError → E)
    (geometry : RustGeometry.PositionError → E) (bad : E)
    (n : Usize) (seed : Root) (p : Slice U8) : Result (Option transcript.Read) := do
  let iv ← RustRoster.v5_initial_domain
  NativeWalk.first (hooks error geometry) bad iv n seed p

theorem first_checked (error : TranscriptVerifierError → E)
    (geometry : RustGeometry.PositionError → E) (bad : E)
    (n : Usize) (seed : Root) (p : Slice U8) :
    NativeSchedule.replay n seed p ⦃ es =>
      first error geometry bad n seed p ⦃ out =>
        Reads (ReadStore.represents ReadStore.capture (bytes p)) out es ⦄ ⦄ := by
  obtain ⟨iv,eq,correct⟩ := found TapeSponge.v5_iv
  unfold first
  rw [eq,bind_ok]
  exact first_corresponds error geometry bad iv correct n seed p

end Compact.Portable.ReaderOpening
