module
public import StackTape.Types
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result

def ops.F192.new (x y z : U64) : Result ops.F192 := ok ⟨x,y,z⟩

def scalarWords (x : RustNonce.field.E) : ops.E := ⟨x.c0,x.c1,x.c2⟩

def ops.Transcript.next_scalar (t : ops.Transcript) :
    Result (core.result.Result ops.E ops.VerifierError × ops.Transcript) := do
  let (result, after) ← RustNonce.transcript.Transcript.next_scalar t
  match result with
  | .Ok value => ok (.Ok (scalarWords value), after)
  | .Err error => ok (.Err error, after)

def ops.Transcript.sample (t : ops.Transcript) : Result (ops.E × ops.Transcript) := do
  let (value, after) ← RustNonce.transcript.Transcript.sample t
  ok (scalarWords value, after)

def ops.Reduction.new := RustReduction.reduce_new
def ops.Reduction.round := RustReduction.reduce_round
end RustStackTape
