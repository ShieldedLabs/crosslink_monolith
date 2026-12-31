module
public import NativeInitialExit
public import Stack.Compression

/-! The second translation of the same read_sumcheck uses the actual
    checked transcript. Reduction state and error types are shared. -/
@[expose] public section
namespace RustStackTape
abbrev ops.F192 := RustReduction.ops.F192
abbrev ops.Reduction := RustReduction.Reduction
abbrev ops.Transcript := Compact.Portable.ReaderNonce.T
abbrev ops.VerifierError := RustNonce.TranscriptVerifierError
abbrev ops.RoundError := RustReduction.RoundError
end RustStackTape
