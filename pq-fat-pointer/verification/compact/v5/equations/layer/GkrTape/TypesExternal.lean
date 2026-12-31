module
public import StackTape.Run
@[expose] public section
namespace RustGkrTape
abbrev ops.F192 := RustWide.field.gf2_64x3.F192
abbrev ops.Transcript := Compact.Portable.ReaderNonce.T
abbrev ops.VerifierError := RustNonce.TranscriptVerifierError
end RustGkrTape
