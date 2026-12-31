module
public import Ring.Types
public import RustSquare.Bridge
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Result ScalarBridge
noncomputable section

def field.E.Insts.CoreCloneClone.clone (x : E) : Result E := ok x
def field.E.ZERO : Result E := ok zero
def field.E.ONE : Result E := ok one
def gen : E := ⟨2#u64, 0#u64, 0#u64⟩
def field.E.GEN : Result E := ok gen
def field.E.square (x : E) : Result E := do
  let y ← RustSquare.square (RustSquare.fromE x)
  ok (RustSquare.toE y)

theorem square_model (x : E) : field.E.square x = ok (times x x) := by
  simp only [field.E.square, RustSquare.square_ok, bind_ok]
  rfl
def field.E.Insts.CoreOpsArithMulEE.mul := RustField.mul
theorem mul_model (x y : E) : field.E.Insts.CoreOpsArithMulEE.mul x y = ok (times x y) :=
  mul_ok x y
def field.E.Insts.CoreOpsArithMulAssignE.mul_assign := field.E.Insts.CoreOpsArithMulEE.mul
def field.E.Insts.CoreOpsArithAddEE.add := RustField.add
theorem add_model (x y : E) : field.E.Insts.CoreOpsArithAddEE.add x y = ok (plus x y) :=
  add_ok x y
def field.E.Insts.CoreOpsArithAddAssignE.add_assign := field.E.Insts.CoreOpsArithAddEE.add

end
end RustRing
