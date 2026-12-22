module
public import RustArm.Types
public import RustWide.Bridge
@[expose] public section
open Aeneas Aeneas.Std Result
namespace RustArm
abbrev Pair := U64 × U64
abbrev W := Std.Array U64 2#usize

class RegisterCast (S D : Type) where
  run : S → Result D

instance : RegisterCast Pair W where
  run x := ok (Std.Array.make 2#usize [x.1,x.2])

instance : RegisterCast W Pair where
  run x := ok (x.val[0]?.getD 0#u64, x.val[1]?.getD 0#u64)

instance : RegisterCast U128 Pair where
  run := RustNeon.core.intrinsics.transmute Pair

def core.intrinsics.transmute {S : Type} (D : Type) [RegisterCast S D] (x : S) : Result D :=
  RegisterCast.run x
end RustArm
