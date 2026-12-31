module
public import Legacy.RustField.ScalarBridge
public import Legacy.RustNonce.Types
public import RustPaths

/-! The retained target is the checked field element. The native closure
    has an explicit call effect, including potential failure or divergence. -/
@[expose] public section
namespace RustExit
open Aeneas Aeneas.Std
abbrev typed.VerifierError := RustNonce.TranscriptVerifierError
abbrev typed.Path := RustPaths.Path
abbrev typed.E := ScalarBridge.E
abbrev typed.Basis := Slice typed.E → Result typed.E
abbrev typed.Read := RustNonce.transcript.Read
abbrev typed.Transcript := RustNonce.transcript.Transcript
end RustExit
