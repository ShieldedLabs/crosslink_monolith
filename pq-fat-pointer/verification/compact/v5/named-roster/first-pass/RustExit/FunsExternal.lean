module
public import RustExit.Types
public import Legacy.RustNonce.Funs
public import Legacy.RustRoster

/-! The v5 IV and transcript finish use their separately checked models.
    The caller sees an ordinary error as rejection. -/
@[expose] public section
namespace RustExit
open Aeneas Aeneas.Std

abbrev typed.Transcript.finish := RustNonce.transcript.Transcript.finish
abbrev typed.v5_initial_domain := HistoricalRoster.v5_initial_domain

abbrev Reduce := Instance → Slice U8 → Digest → Digest →
  Result (core.result.Result (Opening typed.Basis) Error)

abbrev VerifyWhir := typed.Transcript → Usize → Usize → Usize → typed.E →
  Digest → typed.Basis → Result (core.result.Result Unit typed.VerifierError × typed.Transcript)

class Callbacks where
  reduce : Reduce
  whir : VerifyWhir

abbrev typed.reduce_stack [x : Callbacks] := x.reduce
abbrev typed.verify_whir [x : Callbacks] := x.whir

end RustExit
