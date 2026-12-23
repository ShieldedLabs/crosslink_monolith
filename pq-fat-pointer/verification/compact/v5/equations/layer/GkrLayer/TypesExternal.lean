module
public import RustWide.Bridge
@[expose] public section
namespace RustGkrLayer

abbrev ops.F192 := RustWide.field.gf2_64x3.F192
inductive ops.VerifierError where
  | scalar
  | schedule
inductive Event where
  | value (x : ops.F192)
  | challenge (x : ops.F192)
  | failed (err : ops.VerifierError)
abbrev ops.Transcript := List Event

end RustGkrLayer
