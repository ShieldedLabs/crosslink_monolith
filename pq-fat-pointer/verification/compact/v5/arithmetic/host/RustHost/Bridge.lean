module
public import RustHost.Funs
@[expose] public section
namespace RustHost
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol

theorem select_low (a : U64) :
    lane ⟨(UScalar.hcast .I64 a).bv.setWidth 128⟩ ((0#i32 : I32).bv.getLsbD 0) = a := by
  change (⟨(a.bv.setWidth 128).setWidth 64⟩ : U64) = a
  simp

theorem product_correct (a b : U64) : acceleration.product a b = ok (RustField.product a b) := by
  have bit4 : (0#i32 : I32).bv.getLsbD 4 = (0#i32 : I32).bv.getLsbD 0 := by decide
  simp only [acceleration.product, core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128,
    core.core_arch.x86_64.sse2._mm_cvtsi64_si128, core.intrinsics.transmute,
    lift, bind_ok, bit4, select_low, ← product_eq]

def toE (a : field.E) : E := ⟨a.c0,a.c1,a.c2⟩
def ofE (a : E) : field.E := ⟨a.c0,a.c1,a.c2⟩

theorem reduce_eq (x : U128) : field.reduce x = ok (RustField.reduced x) :=
  RustField.reduce_ok x

theorem mul_ok (a b : field.E) : RustHost.mul a b = ok (ofE (times (toE a) (toE b))) := by
  simp only [RustHost.mul, field.E.Insts.CoreOpsArithMulEE.mul, product_correct,
    lift, bind_ok, reduce_eq, field.E.new, times, ofE, toE]

theorem mul_correct (a b : field.E) :
    ∃ r, RustHost.mul a b = ok r ∧ scalar (toE r) = Algebra.mul (scalar (toE a)) (scalar (toE b)) :=
  ⟨_, mul_ok _ _, times_scalar _ _⟩
end RustHost
