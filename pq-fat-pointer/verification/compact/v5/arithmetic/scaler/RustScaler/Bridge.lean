module
public import RustScaler.Funs
public import RustField.Bound
@[expose] public section
namespace RustScaler
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol

theorem new_plain (r : field.E) (uses : Std.Usize) (hu : uses.val < 256) :
    multilinear.Scaler.new r uses = ok (multilinear.Scaler.Plain r) := by
  have h : ¬uses ≥ 256#usize := Nat.not_le_of_gt hu
  rw [multilinear.Scaler.new, ite_eq_right h]

theorem scale_ok (r x : field.E) (uses : Std.Usize) (hu : uses.val < 256) :
    multilinear.scale_once r uses x = ok (ofE (times (toE x) (toE r))) := by
  simp only [multilinear.scale_once, new_plain _ _ hu, bind_ok, multilinear.Scaler.mul,
    field.E.Insts.CoreOpsArithMulEE.mul, mul_ok]

theorem scale_correct (r x : field.E) (uses : Std.Usize) (hu : uses.val < 256) :
    ∃ y, multilinear.scale_once r uses x = ok y ∧
      scalar (toE y) = Algebra.mul (scalar (toE x)) (scalar (toE r)) :=
  ⟨_,scale_ok r x uses hu, times_scalar _ _⟩

theorem residual_correct (g : Shape) (v : Level) (hv : v ∈ levels g) (hf : v.final = true)
    (len : Nat) (hlen : len ≤ 2^v.remaining) (r x : field.E) (uses : Std.Usize)
    (hu : uses.val = len / 2) :
    ∃ y, multilinear.scale_once r uses x = ok y ∧
      scalar (toE y) = Algebra.mul (scalar (toE x)) (scalar (toE r)) :=
  scale_correct r x uses (hu ▸ (residual_plain g v hv hf len hlen).2)

theorem lane_correct (g : Shape) (v : Level) (hv : v ∈ levels g)
    (k : Nat) (hk : k < v.folds) (r x : field.E) (uses : Std.Usize)
    (hu : uses.val = 2^k) :
    ∃ y, multilinear.scale_once r uses x = ok y ∧
      scalar (toE y) = Algebra.mul (scalar (toE x)) (scalar (toE r)) :=
  scale_correct r x uses (hu ▸ (eq_kernel_plain g v hv k hk).2)
end RustScaler
