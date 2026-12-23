module
public import LinksTape.Types
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result
noncomputable section

def ops.F192.Insts.CoreCmpPartialEqF192.eq (a b : ops.F192) : Result Bool :=
  ok (RustPackDot.value a == RustPackDot.value b)
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul

def toWords (x : ops.F192) : ops.E := (x.c0,x.c1,x.c2)
def fromWords (x : ops.E) : ops.F192 := ⟨x.1,x.2.1,x.2.2⟩
def wordValue (x : ops.E) := RustPackDot.value (fromWords x)
def fromNative (x : RustNonce.field.E) : ops.E := (x.c0,x.c1,x.c2)
def asVec {α β : Type} (f : α → β) (xs : alloc.vec.Vec α) : alloc.vec.Vec β :=
  alloc.vec.Vec.from (xs.val.map f) ((List.length_map f).trans_le xs.property)

def ops.samples (t : ops.Transcript) (n : Usize) :
    Result (alloc.vec.Vec ops.F192 × ops.Transcript) := do
  let (xs,u) ← RustNonce.transcript.Transcript.samples t n
  ok (asVec (fromWords ∘ fromNative) xs,u)

def ops.Transcript.next_scalars (t : ops.Transcript) (n : Usize) :
    Result (core.result.Result (alloc.vec.Vec ops.E) ops.VerifierError × ops.Transcript) := do
  let (r,u) ← RustNonce.transcript.Transcript.next_scalars t n
  match r with
  | .Ok xs => ok (.Ok (asVec fromNative xs),u)
  | .Err _ => ok (.Err 2#u8,u)

def ops.Transcript.next_scalar (t : ops.Transcript) :
    Result (core.result.Result ops.E ops.VerifierError × ops.Transcript) := do
  let (r,u) ← RustNonce.transcript.Transcript.next_scalar t
  match r with
  | .Ok x => ok (.Ok (fromNative x),u)
  | .Err _ => ok (.Err 2#u8,u)

def ops.Transcript.sample (t : ops.Transcript) : Result (ops.E × ops.Transcript) := do
  let (x,u) ← RustNonce.transcript.Transcript.sample t
  ok (fromNative x,u)

def ops.F192.Insts.CoreCloneClone.clone (x : ops.F192) : Result ops.F192 := ok x
def ops.F192.ZERO := RustReduction.ops.F192.ZERO
def ops.F192.Insts.CoreOpsArithAddF192F192.add := RustWide.add
def ops.eq_table_checked := RustEqChecked.eq_table_checked
def ops.from_scalar (a : ops.E) : Result ops.F192 := ok (fromWords a)
def ops.packed_dot := @RustPackDot.packed_dot

end
end RustLinksTape
