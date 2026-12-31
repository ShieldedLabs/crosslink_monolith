module
public import RustEntry.Types

/-!
The entry projection compiles against the unmodified compact crate.
Use its independently translated functions with both fields of the
projected Kernel in their original order.
-/
@[expose] public section
namespace RustEntry
open Compact.Portable

def toRoster {K T : Type} (k : rust_roster.Kernel K T) : RustRoster.Kernel K T :=
  ⟨k.read,k.equations⟩

abbrev rust_roster.verify {K T : Type} (k : rust_roster.Kernel K T) :=
  RustRoster.verify (toRoster k)
abbrev rust_roster.verify_for {K T : Type} (k : rust_roster.Kernel K T) :=
  RustRoster.verify_for (toRoster k)

abbrev v5.Native.Insts.Rust_rosterKernelTape.read [s : RustEquations.SecondPass] :=
  NamedRoster.NativeSolverEntry.read s
abbrev v5.Native.Insts.Rust_rosterKernelTape.equations [s : RustEquations.SecondPass] :=
  NamedRoster.NativeSolverEntry.equations s

end RustEntry
