module
public import RustNonce.Types

/-! Concrete carriers from the independently pinned native transcript projection. -/
@[expose] public section
namespace RustWalk

abbrev typed.VerifierError := RustNonce.TranscriptVerifierError
abbrev typed.Read := RustNonce.transcript.Read
abbrev typed.Transcript := RustNonce.transcript.Transcript

end RustWalk
