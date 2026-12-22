module
public import RustField.Equations
@[expose] public section
namespace Deferred
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
noncomputable section
abbrev Acc := U128 × U128 × U128
def zero : Acc := (0#u128,0#u128,0#u128)
def merge (x y : Acc) : Acc := (x.1 ^^^ y.1,x.2.1 ^^^ y.2.1,x.2.2 ^^^ y.2.2)
def finish (x : Acc) : E :=
  ⟨RustField.reduced x.1, RustField.reduced x.2.1, RustField.reduced x.2.2⟩
def byBase (a : E) (k : U64) : Acc :=
  (RustField.product a.c0 k,RustField.product a.c1 k,RustField.product a.c2 k)

theorem finish_merge (x y : Acc) : finish (merge x y) = plus (finish x) (finish y) := by
  simp only [finish, merge, plus, RustField.reduced_xor]

theorem finish_zero : finish zero = ScalarBridge.zero := by
  unfold finish zero ScalarBridge.zero
  have h : RustField.reduced 0#u128 = 0#u64 := by decide +kernel
  simp only [h]

theorem byBase_eq (a : E) (k : U64) :
    scalar (finish (byBase a k)) = Algebra.mul (scalar a) k.val := by
  have h := base_correct
  unfold BaseCorrect at h
  have z (x : U64) : Algebra.kmul x.val 0 = 0 := by
    change Algebra.kmul x.val (0#u64 : U64).val = _
    rw [← h, product_zero]
    decide +kernel
  let b : E := ⟨k,0#u64,0#u64⟩
  have e : scalar b = k.val := by
    simp [b, scalar]
  rw [← e]
  simp only [Algebra.mul, limb0, limb1, limb2]
  simp only [b, finish, byBase, scalar, h, show (0#u64 : U64).val = 0 by rfl, z,
    Nat.xor_zero, Nat.zero_xor]

theorem fold_merge (xs : List Acc) (start : Acc) :
    finish (xs.foldl merge start) = (xs.map finish).foldl plus (finish start) := by
  induction xs generalizing start with
  | nil => rfl
  | cons x xs ih => rw [List.foldl_cons, ih, finish_merge, List.map_cons, List.foldl_cons]

theorem dot_eq {T : Type} (castE : T → E) (wide : T → T → Acc)
    (model : ∀ x y, scalar (finish (wide x y)) =
        Algebra.mul (scalar (castE x)) (scalar (castE y)))
    (xs ys : List T) :
    scalar (finish ((List.zipWith wide xs ys).foldl merge zero)) =
      Algebra.dot (xs.map (scalar ∘ castE)) (ys.map (scalar ∘ castE)) := by
  rw [fold_merge, finish_zero, sum_eq, zero_scalar]
  have eq : ((List.zipWith wide xs ys).map finish).map scalar =
      List.zipWith Algebra.mul (xs.map (scalar ∘ castE)) (ys.map (scalar ∘ castE)) := by
    induction xs generalizing ys with
    | nil => simp
    | cons x xs ih =>
      cases ys <;> simp only [List.map_cons,List.map_nil,List.zipWith_cons_cons,List.zipWith_nil_right,
        Function.comp_apply, model, ih]
  rw [eq]
  rfl
end
end Deferred
