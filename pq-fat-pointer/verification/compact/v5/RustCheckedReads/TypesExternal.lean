module
public import RustNonce.Funs
public import RustField.Unit

/-! The read adapter reuses the exact native transcript and error types. -/
@[expose] public section
namespace RustCheckedReads.transcript
abbrev Transcript := RustNonce.transcript.Transcript
abbrev VerifierError := RustNonce.TranscriptVerifierError
end RustCheckedReads.transcript
