module
public import RustWhirLookup.Types

/- The Option residual helper emitted by rustc uses assume. A false premise
   is modeled as failure. A successful execution therefore requires it to
   hold on every visited path. -/
@[expose] public section
open Aeneas Aeneas.Std
namespace RustWhirLookup
/-- The only inhabitant of Option Never is None. -/
instance : Discriminant (Option Never) Isize where
  read_discriminant
    | none => 0#isize
    | some impossible => nomatch impossible

def core.intrinsics.assume (p : Bool) : Result Unit :=
  if p then .ok () else .fail .undef
end RustWhirLookup
