module
public import RustField.Kmul
public import RustField.ScalarBridge
@[expose] public section
open Aeneas Aeneas.Std Result RustField
open FlatProtocol FlatProtocol.Algebra
namespace ScalarBridge

/-- Remaining arithmetic contract for a single base product. The inputs
and output are the actual machine words, with no premise on their values. -/
def BaseCorrect : Prop := ∀ a b : U64,
    (reduced (product a b)).val = kmul a.val b.val

/-- The six calls from the generated evaluator, before reduction. -/
noncomputable def times (a b : E) : E :=
  let p := product a.c0 b.c0
  let q := product a.c1 b.c1
  let r := product a.c2 b.c2
  let m := product (a.c0 ^^^ a.c1) (b.c0 ^^^ b.c1) ^^^ p ^^^ q
  let n := product (a.c0 ^^^ a.c2) (b.c0 ^^^ b.c2) ^^^ p ^^^ r ^^^ q
  let o := product (a.c1 ^^^ a.c2) (b.c1 ^^^ b.c2) ^^^ q ^^^ r
  ⟨reduced (p ^^^ o), reduced (m ^^^ o ^^^ r), reduced (n ^^^ r)⟩

theorem mul_ok (a b : E) : RustField.mul a b = ok (times a b) := by
  simp only [RustField.mul, field.E.Insts.CoreOpsArithMulEE.mul, field.E.new, lift, bind_ok,
    product_ok, reduce_ok, times]

private theorem cross_cancel (p q u v : ℕ) :
    (p ^^^ u ^^^ (v ^^^ q) ^^^ p ^^^ q) = (u ^^^ v) := by
  calc
    _ = ((p ^^^ p) ^^^ (q ^^^ q) ^^^ (u ^^^ v)) := by ac_rfl
    _ = _ := by simp

theorem cross (a b x y : ℕ) :
    (kmul (a ^^^ b) (x ^^^ y) ^^^ kmul a x ^^^ kmul b y) = (kmul a y ^^^ kmul b x) := by
  rw [kmul_left, kmul_right, kmul_right]
  exact cross_cancel ..

theorem times_eq (h : BaseCorrect) (a b : E) :
    scalar (times a b) = Algebra.mul (scalar a) (scalar b) := by
  unfold BaseCorrect at h
  simp only [Algebra.mul, limb0, limb1, limb2]
  simp only [scalar, times, reduced_xor, val_xor, h, cross]
  rw [Nat.xor_assoc (kmul a.c0.val b.c2.val), Nat.xor_comm (kmul a.c2.val b.c0.val),
    ← Nat.xor_assoc (kmul a.c0.val b.c2.val)]

theorem mul_correct (h : BaseCorrect) (a b : E) :
    ∃ r, RustField.mul a b = ok r ∧ scalar r = Algebra.mul (scalar a) (scalar b) :=
  ⟨times a b, mul_ok a b, times_eq h a b⟩

end ScalarBridge
