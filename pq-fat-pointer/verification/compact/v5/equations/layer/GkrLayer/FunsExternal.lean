module
public import GkrLayer.Types
@[expose] public section
namespace RustGkrLayer
open Aeneas Aeneas.Std Result

def ops.F192.Insts.CoreOpsArithAddF192F192.add := RustWide.add
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul
def ops.F192.new (x y z : U64) : Result ops.F192 := ok ⟨x,y,z⟩

def asE (x : ops.F192) : ops.E := ⟨x.c0,x.c1,x.c2⟩

def ops.Transcript.next_scalar (t : ops.Transcript) :
    Result (core.result.Result ops.E ops.VerifierError × ops.Transcript) :=
  match t with
  | .value x :: rest => ok (.Ok (asE x), rest)
  | .failed err :: rest => ok (.Err err, rest)
  | _ => ok (.Err .schedule, t)

def ops.Transcript.sample (t : ops.Transcript) : Result (ops.E × ops.Transcript) :=
  match t with
  | .challenge x :: rest => ok (asE x, rest)
  | _ => fail Error.panic

end RustGkrLayer
