module
public import RustCheckedFold.Types

/-! Use the extracted constructor and arithmetic without an oracle. -/
@[expose] public section
namespace RustCheckedFold.field
open Aeneas Aeneas.Std Result
def E.Insts.CoreOpsArithAddEE.add := RustField.add
def E.Insts.CoreOpsArithMulEE.mul := RustField.mul
def E.new := RustField.field.E.new
-- Field E is #[derive(Clone, Copy)] on exactly three u64 limbs.
def E.Insts.CoreCloneClone.clone (a : E) : Result E := ok a
def E.ONE : Result E := ok ScalarBridge.one
def E.ZERO : Result E := ok ScalarBridge.zero
-- PartialEq is derived over all three u64 fields in declaration order.
def E.Insts.CoreCmpPartialEqE.eq (a b : E) : Result Bool :=
  ok (a.c0 == b.c0 && a.c1 == b.c1 && a.c2 == b.c2)
end RustCheckedFold.field
