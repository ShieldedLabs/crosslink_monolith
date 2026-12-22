module
public import TapeBuffer
/-! Handwritten carrier for proof_hash::Transcript, a single compact::TapeBuffer. -/
@[expose] public section
namespace RustNonce
abbrev proof_hash.Transcript := Compact.Portable.TapeBuffer.Buffer
end RustNonce
