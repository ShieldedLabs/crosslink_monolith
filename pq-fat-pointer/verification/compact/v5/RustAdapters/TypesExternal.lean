module
public import RustWalk.Types

/-! Concrete carriers for the typed transcript interface. -/
@[expose] public section
namespace RustAdapters

abbrev typed.Error := RustWalk.CallerError
abbrev typed.VerifierError := RustNonce.TranscriptVerifierError
abbrev typed.K := RustNonce.field.K
abbrev typed.State := RustNonce.transcript.Transcript

end RustAdapters
