module
public import RustEquations.Types
public import RustInstance.Funs
public import Legacy.RustWalk.Funs

/-!
One open implementation dependency. The solver invokes read_equations on the
actual native instance and retained suffix. The caller observes successful
read vectors and ordinary rejection. Aeneas failure or divergence remains
distinct from rejection. No agreement law is assumed by this type.
-/
@[expose] public section
namespace RustEquations
open Aeneas Aeneas.Std

abbrev core.result.Result.ok {T E : Type} := @RustWalk.core.result.Result.ok T E
abbrev typed.Read.Insts.CoreCmpPartialEqRead.eq :=
  RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead.eq
abbrev typed.decode_statement := RustInstance.v5.decode_statement
abbrev typed.instance := RustInstance.v5.instance
abbrev typed.walk := RustWalk.v5.walk

class SecondPass where
  run : typed.Instance → Slice U8 → Result (core.result.Result typed.Read typed.Error)

abbrev typed.read_equations [s : SecondPass] := s.run

end RustEquations
