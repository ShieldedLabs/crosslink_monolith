module
public import GkrTape.Reference
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std alloc.vec

abbrev ops.F192 := RustReduction.ops.F192
abbrev ops.Transcript := Compact.Portable.ReaderNonce.T
abbrev ops.VerifierError := RustNonce.TranscriptVerifierError
abbrev ops.Reduction := RustReduction.Reduction

/-- All four fields of the non-XOF opening, including those not needed by the flat caller. -/
structure ops.BlakeOpening where
  point : Vec ScalarBridge.E
  slices : Vec ScalarBridge.E
  memory_point : Vec ScalarBridge.E
  memory_values : Array ScalarBridge.E 3#usize

/-- Explicit parameters for the linear map and the final weighted dot product. -/
class Callbacks where
  wiring : ops.Reduction → Slice ops.F192 → Slice ops.F192 → ops.F192 → Bool →
    Result (Vec ops.F192 × ops.F192)
  check : Slice ops.F192 → Slice ops.F192 → Slice ops.F192 → Result ops.F192
end RustGkrControl
