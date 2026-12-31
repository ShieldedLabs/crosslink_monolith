module
public import NativeEquations

/-! The exact retained tape from the full native methods extraction. -/
@[expose] public section
namespace RustEntry
abbrev typed.Tape := Compact.Portable.NativeEquations.Tape
end RustEntry
