module
public import RustCheckedRows.Types

/-! Link both scalar operations to the extracted field operations.
    ONE and ZERO have their literal three-u64 encodings. -/
@[expose] public section
namespace RustCheckedRows.field
open Aeneas Aeneas.Std Result

def E.Insts.CoreOpsArithAddEE.add := RustField.add
def E.Insts.CoreOpsArithMulEE.mul := RustField.mul
def E.ONE : Result E := ok ScalarBridge.one
def E.ZERO : Result E := ok ScalarBridge.zero

end RustCheckedRows.field
