module
public import Coeff.Types
@[expose] public section
namespace RustCoefficientInput
open Aeneas Aeneas.Std Result
def ops.F192.Insts.CoreCloneClone.clone (x : ops.F192) : Result ops.F192 := ok x
def fromWords (x : ops.E) : ops.F192 := ⟨x.1,x.2.1,x.2.2⟩
def ops.from_scalar (x : ops.E) : Result ops.F192 := ok (fromWords x)
def ops.packed_coefficients := RustPackCoeff.packed_coefficients
end RustCoefficientInput
