module
public import Dot.Types
@[expose] public section
namespace RustPackDot
open Aeneas Aeneas.Std Result
def ops.F192.ZERO : Result ops.F192 := ok ⟨0#u64,0#u64,0#u64⟩
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul
def ops.F192.Insts.CoreOpsArithAddAssignF192.add_assign := RustWide.add
end RustPackDot
