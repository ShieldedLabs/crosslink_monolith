module
public import RustCheckedDomain.Funs
public import RustSquare.Bridge
public import WhirSubspace

/-! Portable K and E operations called by the checked induced-weight helper.
    The spread and carryless-product routines coincide definitionally with
    the separately verified field extractions. Hardware intrinsics remain
    a separate implementation obligation. -/
@[expose] public section
namespace Compact.Portable.WhirDomain
open Aeneas Aeneas.Std Result ScalarBridge WhirGlue RustCheckedDomain
set_option maxHeartbeats 1600000
set_option maxRecDepth 2200
noncomputable section

theorem clmul_same : field.clmul = RustField.field.clmul := by
  funext x y
  simp only [field.clmul,RustField.field.clmul,field.clmul_low,RustField.field.clmul_low,
    field.clmul_low.M1,RustField.field.clmul_low.M1,field.clmul_low.M2,RustField.field.clmul_low.M2,
    field.clmul_low.M3,RustField.field.clmul_low.M3,field.clmul_low.M0,RustField.field.clmul_low.M0]
theorem reduce_same : field.reduce = RustField.field.reduce := rfl
theorem spread_same : field.spread = RustSquare.field.spread := rfl

theorem low_product (x y : U64) :
    RustField.reduced (RustField.product x y) = product x y :=
  UScalar.eq_of_val_eq ((base_correct x y).trans (product_base x y).symm)

theorem square_ok (x : U64) : field.K.square x = ok (square x) := by
  simp only [field.K.square,spread_same,reduce_same,RustSquare.spread_product,
    RustField.reduce_ok,bind_ok,low_product,square]

theorem base_ok (x y : U64) : field.base_mul x y = ok (product x y) := by
  simp only [field.base_mul,clmul_same,reduce_same,RustField.product_ok,RustField.reduce_ok,
    bind_ok,low_product]

theorem k_mul (x y : U64) : field.K.Insts.CoreOpsArithMulKK.mul x y = ok (product x y) := by
  simp only [field.K.Insts.CoreOpsArithMulKK.mul,base_ok,bind_ok]

theorem k_add (x y : U64) : field.K.Insts.CoreOpsArithAddKK.add x y = ok (x ^^^ y) := by
  simp only [field.K.Insts.CoreOpsArithAddKK.add,lift,bind_ok]

theorem e_mul (x y : E) :
    field.E.Insts.CoreOpsArithMulEE.mul (pack x) (pack y) = ok (pack (times x y)) := by
  simp only [field.E.Insts.CoreOpsArithMulEE.mul,field.E.new,pack,lift,bind_ok,
    clmul_same,reduce_same,RustField.product_ok,RustField.reduce_ok,times]

theorem e_add (x y : E) :
    field.E.Insts.CoreOpsArithAddEE.add (pack x) (pack y) = ok (pack (plus x y)) := by
  simp only [field.E.Insts.CoreOpsArithAddEE.add,field.E.new,pack,lift,bind_ok,plus]

theorem e_one : field.E.ONE = ok (pack one) := by rw [field.E.ONE]; rfl
theorem e_zero : field.E.ZERO = ok (pack zero) := by rw [field.E.ZERO]; rfl

theorem scale (x : E) (y : U64) :
    (⟨product x.c0 y,product x.c1 y,product x.c2 y⟩ : E) = times x (WhirGlue.word y) := by
  apply extE <;> simp only [times_c0,times_c1,times_c2,WhirGlue.word,
    show (0#u64).val = 0 by rfl,product_base,kmul_zero,Nat.xor_zero,Nat.zero_xor]

theorem e_mul_k (x : E) (y : U64) :
    field.E.Insts.CoreOpsArithMulKE.mul (pack x) y = ok (pack (times x (WhirGlue.word y))) := by
  simp only [field.E.Insts.CoreOpsArithMulKE.mul,field.E.new,base_ok,bind_ok,← scale]
  rfl

end
end Compact.Portable.WhirDomain
