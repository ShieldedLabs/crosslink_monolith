module
public import Reduction.Types
@[expose] public section
namespace RustReduction
open Aeneas Aeneas.Std Result

def ops.F192.ZERO : Result ops.F192 := ok ⟨0#u64,0#u64,0#u64⟩

def ops.F192.Insts.CoreCmpPartialEqF192.eq (a b : ops.F192) : Result Bool :=
  ok (decide (a.c0 = b.c0 ∧ a.c1 = b.c1 ∧ a.c2 = b.c2))

def ops.F192.Insts.CoreOpsArithAddF192F192.add := RustWide.add
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul

def ops.F192.ONE : Result ops.F192 := ok ⟨1#u64, 0#u64, 0#u64⟩
def ops.F192.Insts.CoreOpsArithMulAssignF192.mul_assign := RustWide.mul

end RustReduction
