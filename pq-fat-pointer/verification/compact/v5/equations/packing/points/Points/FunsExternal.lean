module
public import Points.Types
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std Result
noncomputable section

def ops.F192.Insts.CoreCloneClone.clone (x : ops.F192) : Result ops.F192 := ok x
def ops.F192.Insts.CoreCmpPartialEqF192.eq (x y : ops.F192) : Result Bool :=
  ok (RustPackDot.value x == RustPackDot.value y)
def toWords (x : ops.F192) : ops.E := (x.c0,x.c1,x.c2)
def fromWords (x : ops.E) : ops.F192 := ⟨x.1,x.2.1,x.2.2⟩
def wordValue (x : ops.E) := RustPackDot.value (fromWords x)
def ops.E.new (a b c : U64) : Result ops.E := ok (a,b,c)
def ops.from_scalar (x : ops.E) : Result ops.F192 := ok (fromWords x)
def ops.to_scalar (x : ops.F192) : Result ops.E := ok (toWords x)
def ops.packed_dot := @RustPackDot.packed_dot
def ops.eq_table_checked := RustEqChecked.eq_table_checked

def ops.Transcript.next_scalars (t : ops.Transcript) (n : Usize) :
    Result (core.result.Result (alloc.vec.Vec ops.E) ops.VerifierError × ops.Transcript) := do
  let (r,u) ← RustNonce.transcript.Transcript.next_scalars t n
  match r with
  | .Ok xs =>
    let words := xs.val.map (fun (x : RustNonce.field.E) => ((x.c0,x.c1,x.c2) : ops.E))
    let room : words.length ≤ Usize.max := by
      have bound := xs.property
      change xs.val.length ≤ Usize.max at bound
      unfold words
      exact (List.length_map _).trans_le bound
    ok (.Ok (alloc.vec.Vec.from words (room)),u)
  | .Err _ => ok (.Err 2#u8,u)

end
end RustPackPoints
