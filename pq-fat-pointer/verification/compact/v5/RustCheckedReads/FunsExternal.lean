module
public import RustCheckedReads.Types

/-! Transparent adapters for the separately translated reader and arithmetic.
    Keep the state returned in both Ok and Err branches of the Rust calls. -/
@[expose] public section
namespace RustCheckedReads
open Aeneas Aeneas.Std Result alloc.vec
namespace field
def pack (x : ScalarBridge.E) : E := ⟨x.c0, x.c1, x.c2⟩
def unpack (x : E) : ScalarBridge.E := ⟨x.c0, x.c1, x.c2⟩
def nativeWord (x : RustNonce.field.E) : E := ⟨x.c0, x.c1, x.c2⟩
def nativeVector (xs : Vec RustNonce.field.E) : Vec E :=
  Vec.from (xs.val.map nativeWord) (by rw [List.length_map]; exact xs.property)
def E.ZERO : Result E := ok (pack ScalarBridge.zero)
def E.Insts.CoreOpsArithAddEE.add (x y : E) : Result E := do
  let z ← RustField.add (unpack x) (unpack y)
  ok (pack z)
def E.Insts.CoreOpsArithMulEE.mul (x y : E) : Result E := do
  let z ← RustField.mul (unpack x) (unpack y)
  ok (pack z)
end field

namespace transcript.Transcript
def sample (t : Transcript) : Result (field.E × Transcript) := do
  let (x, u) ← RustNonce.transcript.Transcript.sample t
  ok (field.nativeWord x, u)
def next_scalar (t : Transcript) :
    Result (core.result.Result field.E VerifierError × Transcript) := do
  let (r, u) ← RustNonce.transcript.Transcript.next_scalar t
  match r with
  | .Ok x => ok (.Ok (field.nativeWord x), u)
  | .Err e => ok (.Err e, u)
def next_scalars (t : Transcript) (n : Usize) :
    Result (core.result.Result (Vec field.E) VerifierError × Transcript) := do
  let (r, u) ← RustNonce.transcript.Transcript.next_scalars t n
  match r with
  | .Ok xs => ok (.Ok (field.nativeVector xs), u)
  | .Err e => ok (.Err e, u)
end transcript.Transcript
end RustCheckedReads
