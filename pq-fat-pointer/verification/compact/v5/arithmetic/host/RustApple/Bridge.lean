module
public import RustApple.Funs
@[expose] public section
namespace RustApple
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol

theorem product_correct (a b : U64) : acceleration.product a b = ok (RustField.product a b) := by
  simp only [acceleration.product, core.core_arch.aarch64.neon.generated.vmull_p64, ← product_eq]

def toE (a : field.E) : E := ⟨a.c0,a.c1,a.c2⟩
def ofE (a : E) : field.E := ⟨a.c0,a.c1,a.c2⟩

theorem reduce_eq (x : U128) : field.reduce x = ok (RustField.reduced x) :=
  RustField.reduce_ok x

theorem mul_ok (a b : field.E) : RustApple.mul a b = ok (ofE (times (toE a) (toE b))) := by
  simp only [RustApple.mul, field.E.Insts.CoreOpsArithMulEE.mul, product_correct,
    lift, bind_ok, reduce_eq, field.E.new, times, ofE, toE]

theorem mul_correct (a b : field.E) :
    ∃ r, RustApple.mul a b = ok r ∧ scalar (toE r) = Algebra.mul (scalar (toE a)) (scalar (toE b)) :=
  ⟨_, mul_ok _ _, times_scalar _ _⟩
end RustApple
