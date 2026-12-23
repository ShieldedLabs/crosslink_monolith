module
public import RustCheckedVectors.Types

/-! Identical field operations to the shared flat basis equality call. -/
@[expose] public section
namespace RustCheckedVectors
def field.E.ONE := RustBatch.field.E.ONE
def field.E.Insts.CoreOpsArithMulAssignE.mul_assign :=
  RustBatch.field.E.Insts.CoreOpsArithMulAssignE.mul_assign
def field.E.Insts.CoreOpsArithAddEE.add :=
  RustBatch.field.E.Insts.CoreOpsArithAddEE.add
end RustCheckedVectors
