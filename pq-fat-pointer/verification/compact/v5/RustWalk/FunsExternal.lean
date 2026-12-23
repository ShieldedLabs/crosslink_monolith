module
public import RustWalk.Types
public import NativeAdapters

/-! The projected first-pass call sites refer to the existing extracted operations.
Ordinary diagnostic errors are represented by tags. The caller inspects only success
or rejection. Aeneas failure and divergence still propagate through the outer Result. -/
@[expose] public section
namespace RustWalk
open Aeneas Aeneas.Std Result Compact.Portable

/-- Models the two zero-argument error closures used by the walker. -/
def core.option.Option.ok_or_else {T E F : Type}
    (ops : core.ops.function.FnOnce F Unit E) (x : Option T) (f : F) :
    Result (core.result.Result T E) := do
  match x with
  | some a => ok (.Ok a)
  | none =>
    let err ← ops.call_once f ()
    ok (.Err err)

def core.result.Result.ok {T E : Type} (x : core.result.Result T E) : Result (Option T) :=
  match x with
  | .Ok a => Aeneas.Std.Result.ok (some a)
  | .Err _ => Aeneas.Std.Result.ok none

abbrev typed.Read.Insts.CoreCmpPartialEqRead.eq :=
  RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead.eq
abbrev typed.Transcript.new := RustNonce.transcript.Transcript.new
abbrev typed.Transcript.finish := RustNonce.transcript.Transcript.finish
abbrev typed.v5_initial_domain := RustRoster.v5_initial_domain
abbrev typed.whir_queries := RustWhirConfig.whir.whir_queries
abbrev typed.geometry.shape := RustGeometry.shape
abbrev typed.ood.read := RustAdapters.v5.ood.read
abbrev typed.intro.run := RustIntro.run (RustAdapters.introReader NativeAdapters.initialReader)
abbrev typed.outer.run := RustOuter.run (RustAdapters.outerReader NativeAdapters.outer)

end RustWalk
