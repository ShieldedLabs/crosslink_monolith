module
public import VerifyTape.Types
@[expose] public section
namespace RustPackTape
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

def ops.read_layer (t : ops.Transcript) (n : Usize) (claim : ops.F192) :
    Result (core.result.Result ((alloc.vec.Vec ops.F192) × ops.F192) ops.VerifierError × ops.Transcript) := do
  let (out,next) ← RustGkrTape.read_layer t n claim
  match out with
  | .Ok value => ok (.Ok value,next)
  | .Err _ => ok (.Err 2#u8,next)

def ops.eq_table_checked := RustEqChecked.eq_table_checked
def ops.to_scalar (a : ops.F192) : Result ops.E := ok (toWords a)
def ops.from_scalar (a : ops.E) : Result ops.F192 := ok (fromWords a)
def ops.packed_dot := @RustPackDot.packed_dot

def layoutOf {α : Type} (layout : ops.HashLayout α) : RustCoefficientInput.ops.HashLayout α :=
  ⟨layout.high_log,layout.block_log,layout.groups⟩

def checkedFn : core.ops.function.Fn Unit (Slice ops.F192) (alloc.vec.Vec ops.F192) where
  call _ p := RustEqChecked.eq_table_checked p
  FnMutInst := {
    call_mut := fun _ p => do
      let xs ← RustEqChecked.eq_table_checked p
      ok (xs,())
    FnOnceInst := { call_once := fun _ p => RustEqChecked.eq_table_checked p }
  }

def ops.coefficients {α : Type} (layout : ops.HashLayout α)
    (ctx : α) (opening : ops.BlakeOpening) :
    Result (alloc.vec.Vec ops.F192 × alloc.vec.Vec ops.F192) :=
  RustCoefficientInput.coefficients (layoutOf layout) checkedFn ctx
    ⟨opening.point,opening.slices⟩ ()

end
end RustPackTape
