module
public import Aeneas

@[expose] public section
namespace RustFullQuorum
abbrev ops.W := Nat
abbrev ops.Builder := Unit
abbrev ops.Context := Nat → Bool
end RustFullQuorum
