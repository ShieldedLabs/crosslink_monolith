module
public import Batch.Types
@[expose] public section
namespace RustBatch
open Aeneas Aeneas.Std Result ScalarBridge

def field.E.ZERO : Result E := ok zero
def field.E.ONE : Result E := ok one
def field.E.Insts.CoreOpsArithMulAssignE.mul_assign := RustField.mul
def field.E.Insts.CoreOpsArithAddEE.add := RustField.add
def field.E.Insts.CoreOpsArithMulEE.mul := RustField.mul
end RustBatch
