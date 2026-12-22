module
public import Eval.Ledger
@[expose] public section

namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge RustField
noncomputable section

theorem distribute (x y z : U64) :
    product (x ^^^ y) z = (product x z ^^^ product y z) := by
  have lin (n : Nat) : cl (x.val ^^^ y.val) z.val n = (cl x.val z.val n ^^^ cl y.val z.val n) := by
    induction n with
    | zero => simp [cl]
    | succ n ih =>
      simp only [cl.eq_2,ih]
      cases z.val.testBit n <;> simp [Nat.shiftLeft_xor_distrib]
      ac_rfl
  apply UScalar.eq_of_val_eq
  apply congrArg BitVec.toNat
  simp only [UScalar.bv_xor,product_eq,val_xor,lin]
  exact BitVec.ofNat_xor ..

theorem distribute' (x y z : U64) :
    product x (y ^^^ z) = (product x y ^^^ product x z) := by
  rw [product_comm,distribute,product_comm y,product_comm z]

theorem raw0 (a b c d f : Nat) :
    a ^^^ (b ^^^ c ^^^ (d ^^^ f)) ^^^ b ^^^ f = a ^^^ (c ^^^ d) := by
  calc
    _ = a ^^^ (c ^^^ d) ^^^ (b ^^^ b) ^^^ (f ^^^ f) := by ac_rfl
    _ = _ := by simp

theorem raw1 (a b c d f g h : Nat) :
    a ^^^ (b ^^^ c ^^^ (d ^^^ f)) ^^^ (a ^^^ g ^^^ (h ^^^ b)) =
    g ^^^ h ^^^ (c ^^^ d ^^^ f) := by
  calc
    _ = g ^^^ h ^^^ (c ^^^ d ^^^ f) ^^^ (a ^^^ a) ^^^ (b ^^^ b) := by ac_rfl
    _ = _ := by simp

theorem raw2 (a b c d f : Nat) :
    a ^^^ b ^^^ (a ^^^ c ^^^ (d ^^^ f)) = c ^^^ b ^^^ (d ^^^ f) := by
  calc
    _ = c ^^^ b ^^^ (d ^^^ f) ^^^ (a ^^^ a) := by ac_rfl
    _ = _ := by simp

/-- Agreement of all six words before reduction, not only the final value. -/
theorem product_arm (a b : E) :
    ops.product a b = RustArm.mac (RustArm.fromE a) (RustArm.fromE b) := by
  simp only [ops.product,RustMixed.wide,RustXmm.toY,RustMixed.toX,RustArm.mac,
    RustArm.toN,RustArm.fromE,RustNeon.wide,RustYmm.wide,distribute]
  simp only [distribute']
  apply Prod.ext
  · apply UScalar.eq_of_val_eq
    exact raw0 ..
  · apply Prod.ext <;> apply UScalar.eq_of_val_eq
    · exact raw1 ..
    · exact raw2 ..

theorem x86_wide (a b : E) :
    RustXmm.field.gf2_64x3.F192.mul_unreduced (RustMixed.toX a) (RustMixed.toX b) =
      ok ⟨RustMixed.coeffs (ops.product a b)⟩ := RustMixed.wide_ok ..

theorem apple_wide (a b : E) :
    RustArm.wide (RustArm.fromE a) (RustArm.fromE b) = ok ⟨RustMixed.coeffs (ops.product a b)⟩ := by
  rw [product_arm,RustArm.wide_ok]

theorem x86_literal (a : E) (v : U64) :
    RustMixed.mixed ⟨a.c0,a.c1,a.c2⟩ v = ok ⟨RustMixed.coeffs (Deferred.byBase a v)⟩ :=
  RustMixed.mixed_ok ..

theorem apple_literal (a : E) (v : U64) :
    RustArm.mixed (RustArm.fromE a) v = ok ⟨RustMixed.coeffs (Deferred.byBase a v)⟩ :=
  RustArm.mixed_ok ..
end
end RustEval
