module

public import Mathlib.Algebra.Polynomial.Roots
public import Mathlib.Data.Fintype.BigOperators
public import Mathlib.Tactic.Ring

@[expose] public section

/-!
The degree-two check in engine/src/flat/links.rs. Messages consist of
the constant and quadratic coefficients. A strategy can use the entire
challenge history but must choose its message before the next challenge.
We count *all* accepting challenge paths in the interactive model.
-/
namespace FatPointer.LinkSumcheck

open Polynomial
variable {F : Type} [Field F]

def step (s : F) (m : F × F) (t : F) : F :=
  m.1 + t * (s + m.2 + t * m.2)

noncomputable def poly (s : F) (m : F × F) : F[X] :=
  C m.1 + X * (C (s + m.2) + X * C m.2)

theorem poly_eval (s : F) (m : F × F) (t : F) :
    (poly s m).eval t = step s m t := by simp only [poly, step, eval_add, eval_mul, eval_C, eval_X]

theorem quadratic (s : F) (m : F × F) : (poly s m).natDegree ≤ 2 := by
  unfold poly
  apply natDegree_add_le_of_degree_le (by simp)
  apply natDegree_mul_le.trans
  rw [natDegree_X]
  have h : (C (s + m.2) + X * C m.2).natDegree ≤ 1 := by
    apply natDegree_add_le_of_degree_le (by simp)
    exact natDegree_mul_le.trans (by simp)
  omega

variable (two : (1 : F) + 1 = 0)
include two

theorem cancel (x : F) : x+x = 0 := by
  simpa [add_mul] using congrArg (· * x) two

theorem endpoints (s : F) (m : F × F) :
    step s m 0 + step s m 1 = s := by
  simp only [step, zero_mul, one_mul, add_zero]
  rw [← add_assoc, cancel two, zero_add, add_assoc, cancel two, add_zero]

/-- For an honest pair of dot-product terms the compressed recurrence
is exactly the product of the two linearly interpolated factors. -/
theorem fold_product (a b x y t : F) :
    step (a*x+b*y) (a*x,(a+b)*(x+y)) t =
      (a+t*(a+b)) * (x+t*(x+y)) := by
  have eq : a*x + b*y + (a+b)*(x+y) = a*y+b*x := by
    calc
      _ = (a*x+a*x)+(b*y+b*y)+(a*y+b*x) := by ring
      _ = _ := by rw [cancel two, cancel two, zero_add, zero_add]
  simp only [step,eq]
  calc
    _ = (a+t*(a+b))*(x+t*(x+y)) - t*(a*x+a*x) := by ring
    _ = _ := by rw [cancel two, mul_zero, sub_zero]

theorem step_sum {ι : Type} (I : Finset ι) (a b x y : ι → F) (t : F) :
    step (∑ i ∈ I, (a i*x i + b i*y i))
      (∑ i ∈ I, a i*x i, ∑ i ∈ I, (a i+b i)*(x i+y i)) t =
    ∑ i ∈ I, (a i+t*(a i+b i)) * (x i+t*(x i+y i)) := by
  simp_rw [← fold_product two]
  simp only [step, mul_add, Finset.mul_sum, Finset.sum_add_distrib]

variable [Fintype F] [DecidableEq F]

theorem false_round {s u : F} (wrong : s ≠ u) (a b : F × F) :
    (Finset.univ.filter fun t => step s a t = step u b t).card ≤ 2 := by
  have nz : poly s a - poly u b ≠ 0 := by
    intro h
    have eq := sub_eq_zero.mp h
    have ev (t : F) : step s a t = step u b t := by rw [← poly_eval, ← poly_eval, eq]
    exact wrong (by rw [← endpoints two s a, ev, ev, endpoints two])
  apply le_trans _ ((Multiset.toFinset_card_le _).trans ((card_roots' _).trans
    ((natDegree_sub_le (poly s a) (poly u b)).trans (max_le (quadratic _ _) (quadratic _ _)))))
  apply Finset.card_le_card
  intro t ht
  rw [Multiset.mem_toFinset, mem_roots nz, IsRoot.def, eval_sub, poly_eval, poly_eval]
  exact sub_eq_zero.mpr (Finset.mem_filter.mp ht).2

omit two in
/-- Count the challenge sequences for which the final field elements
agree. Agreement with the actual committed opening is a separate check. -/
def paths (honest sent : List F → F × F) : Nat → List F → F → F → Nat
  | 0, _, s, u => if s = u then 1 else 0
  | k+1, hist, s, u => ∑ t : F, paths honest sent k (t::hist)
      (step s (honest hist) t) (step u (sent hist) t)

omit two in
theorem all_paths (h p : List F → F × F) (k : Nat) (hist : List F) (s u : F) :
    paths h p k hist s u ≤ Fintype.card F ^ k := by
  induction k generalizing hist s u with
  | zero => simp [paths]; split <;> simp
  | succ k ih =>
    rw [paths]
    apply (Finset.sum_le_sum fun t _ => ih (t::hist) _ _).trans
    simp [pow_succ']

omit two in
theorem perfect_completeness (h : List F → F × F) (k : Nat) (hist : List F) (s : F) :
    paths h h k hist s s = Fintype.card F ^ k := by
  induction k generalizing hist s with
  | zero => simp [paths]
  | succ k ih => simp [paths,ih,pow_succ']

/-- For independent uniform field challenges, a false initial claim
becomes true on at most a 2k / |F| fraction of k-round paths. -/
theorem soundness (h p : List F → F × F) (k : Nat) (hist : List F)
    (s u : F) (wrong : s ≠ u) :
    paths h p k hist s u * Fintype.card F ≤ (2*k) * Fintype.card F ^ k := by
  induction k generalizing hist s u with
  | zero => simp [paths,wrong]
  | succ k ih =>
    let q := Fintype.card F
    let A := fun t => step s (h hist) t
    let B := fun t => step u (p hist) t
    rw [paths, Finset.sum_mul]
    calc
      _ ≤ ∑ t : F, ((2*k)*q^k + if A t = B t then q^k*q else 0) := by
        apply Finset.sum_le_sum
        intro t _
        split
        · exact (Nat.mul_le_mul_right _ (all_paths _ _ _ _ _ _)).trans (Nat.le_add_left _ _)
        · rename_i neq
          rw [Nat.add_zero]
          exact ih _ _ _ neq
      _ = q*((2*k)*q^k) + (Finset.univ.filter fun t => A t = B t).card * (q^k*q) := by
        rw [Finset.sum_add_distrib, ← Finset.sum_filter, Finset.sum_const, Finset.sum_const]
        simp [q]
      _ ≤ q*((2*k)*q^k) + 2*(q^k*q) :=
        Nat.add_le_add_left (Nat.mul_le_mul_right _ (false_round two wrong (h hist) (p hist))) _
      _ = _ := by dsimp [q]; ring

end FatPointer.LinkSumcheck
