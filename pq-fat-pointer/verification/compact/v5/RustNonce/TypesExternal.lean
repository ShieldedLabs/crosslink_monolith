module
public import TapeBuffer
/-! Handwritten carrier for proof_hash::Transcript, a single compact::TapeBuffer. -/
@[expose] public section
namespace RustNonce
abbrev proof_hash.Transcript := Compact.Portable.TapeBuffer.Buffer

/-- The digest loop consumes a fixed array from the front, by value. -/
structure core.array.iter.IntoIter (α : Type) (_n : Aeneas.Std.Usize) where
  remaining : List α

abbrev compact.TapeBuffer := RustRoster.TapeBuffer

end RustNonce
