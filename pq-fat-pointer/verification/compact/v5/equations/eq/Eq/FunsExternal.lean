module
public import Eq.Types
@[expose] public section
namespace RustEqChecked
open Aeneas Aeneas.Std Result
def ops.F192.ONE : Result ops.F192 := ok (RustWide.ofE ScalarBridge.one)
def ops.F192.Insts.CoreOpsArithAddF192F192.add := RustWide.add
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul
end RustEqChecked
