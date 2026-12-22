module
public import Packing.Types
@[expose] public section
namespace RustPackCoeff
open Aeneas Aeneas.Std Result
def ops.F192.ZERO : Result ops.F192 := ok ⟨0#u64,0#u64,0#u64⟩
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul
end RustPackCoeff
