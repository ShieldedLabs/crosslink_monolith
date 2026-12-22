module
public import RustCheckedFold.Types

/-! Use the extracted constructor and arithmetic without an oracle. -/
@[expose] public section
namespace RustCheckedFold.field
def E.Insts.CoreOpsArithAddEE.add := RustField.add
def E.Insts.CoreOpsArithMulEE.mul := RustField.mul
def E.new := RustField.field.E.new
end RustCheckedFold.field
