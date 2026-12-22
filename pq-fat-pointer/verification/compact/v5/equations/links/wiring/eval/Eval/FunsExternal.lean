module
public import Eval.Types
@[expose] public section
namespace RustEval.ops
open Aeneas Aeneas.Std Result ScalarBridge
noncomputable section
def product (x y : F192) := RustMixed.wide (RustMixed.toX x) (RustMixed.toX y)
def F192.mul_unreduced (x y : F192) : Result F192Unreduced := ok (product x y)
def F192.mul_base_unreduced (x : F192) (y : F64) : Result F192Unreduced := ok (Deferred.byBase x y)
def F192.Insts.CoreOpsArithAddAssignF192.add_assign (x y : F192) : Result F192 := ok (plus x y)
def F192Unreduced.Insts.CoreOpsBitBitXorAssignF192Unreduced.bitxor_assign
    (x y : F192Unreduced) : Result F192Unreduced := ok (Deferred.merge x y)
end
end RustEval.ops
