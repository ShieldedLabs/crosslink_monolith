module
public import NativeSolverEntry

/-! The exact retained tape from the full native methods extraction. -/
@[expose] public section
namespace RustEntry
abbrev typed.Tape := NamedRoster.NativeSolverEntry.Tape
end RustEntry
