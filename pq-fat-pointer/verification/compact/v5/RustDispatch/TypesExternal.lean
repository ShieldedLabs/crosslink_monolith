module
public import NativeOpeningLaw
public import WhirGlue

/-! The request vector stays empty in the checked standalone branch.
    The deferred request type is private to the other branch. -/
@[expose] public section
namespace RustDispatch
open Compact.Portable
abbrev typed.E := ScalarBridge.E
abbrev typed.Digest := Root
abbrev typed.Basis := NativeExit.Basis
abbrev typed.WhirRequest := Unit
abbrev typed.GluedClaim := WhirGlue.Claim
abbrev typed.VerifierError := RustNonce.TranscriptVerifierError
abbrev typed.Transcript := ReaderNonce.T
end RustDispatch
