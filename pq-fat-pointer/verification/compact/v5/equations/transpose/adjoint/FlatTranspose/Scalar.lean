module
public import FlatTranspose.Wiring
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset FlatProtocol
noncomputable section

theorem s_add (x y : E) : scalar (x + y) = (scalar x ^^^ scalar y) := plus_eq _ _
theorem s_mul (x y : E) : scalar (x * y) = Algebra.mul (scalar x) (scalar y) := times_scalar _ _
theorem s_zero : scalar 0 = 0 := rfl
theorem s_one : scalar 1 = 1 := rfl
theorem s_gen : scalar gen = 2 := scalar_ofScalar _ (by decide)

theorem sum_map (f : Nat → E) (n : Nat) :
    scalar (∑ i ∈ range n, f i) = Algebra.sum ((List.range n).map (fun i => scalar (f i))) := by
  induction n with
  | zero => rw [sum_range_zero, s_zero]; rfl
  | succ n ih =>
    rw [sum_range_succ, s_add, ih]
    simp [Algebra.sum, List.range_succ]

theorem poly_map (t : E) (f : Nat → E) (n : Nat) :
    scalar (∑ j ∈ range n, t^j * f j) =
      Algebra.poly ((List.range n).map (fun j => scalar (f j))) (scalar t) := by
  induction n generalizing f with
  | zero => rw [sum_range_zero, s_zero]; rfl
  | succ n ih =>
    rw [sum_range_succ', pow_zero, one_mul, add_comm]
    have h : (∑ i ∈ range n, t^(i+1)*f (i+1)) = t * ∑ i ∈ range n, t^i * f (i+1) := by
      rw [mul_sum]
      apply sum_congr rfl
      intro i hi
      rw [pow_succ', mul_assoc]
    rw [h, s_add, s_mul, ih (fun i => f (i+1)), List.range_succ_eq_map]
    simp only [Algebra.poly, List.map_cons, List.map_map, Function.comp_def, List.foldr_cons]

theorem limb_scalar (row : Nat → E) (i : Nat) :
    scalar (limbValue row i) =
      Algebra.poly ((List.range 64).map (fun j => scalar (row (64*i+j)))) 2 := by
  unfold limbValue
  rw [poly_map gen (fun j => row (64*i+j)), s_gen]

def basis (rs : List E) (i : Nat) := eqWords rs (bitsWords rs.length i)

theorem basis_scalar (rs : List E) (i : Nat) :
    scalar (basis rs i) = Algebra.atIndex (rs.map scalar) i := by
  rw [basis, eq_correct, bits_map, Algebra.atIndex, List.length_map]

theorem basis_exact (rs : List E) (i : Nat) (hi : i < 2^rs.length) :
    (weights rs)[i]?.getD zero = basis rs i := by
  have h : i < (weights rs).length := by rwa [weights_length]
  rw [List.getElem?_eq_getElem h, Option.getD_some, weights_get, basis]

theorem table_scalar (rs : List E) :
    (weights rs).map scalar = (Algebra.eqTable (rs.map scalar)).toList := by
  induction rs using List.reverseRecOn with
  | nil => rfl
  | append_singleton rs r ih =>
    simp only [Algebra.eqTable, List.map_append, List.map_cons, List.map_nil,
      List.foldl_append, List.foldl_cons, List.foldl_nil, List.toList_toArray] at ih ⊢
    rw [weights_snoc, doubleWeights, List.map_append, ← ih]
    apply congrArg₂ (· ++ ·)
    · simp only [List.map_map]
      apply List.map_congr_left
      intro x _
      have wide : times (plus one r) x = plus x (times r x) := by
        rw [times_comm, times_plus, times_one, times_comm x]
      simp only [Function.comp_apply, ← wide, times_scalar, plus_eq, one_scalar]
    · simp only [List.map_map]
      apply List.map_congr_left
      intro x _
      exact times_scalar _ _

theorem gate_scalar (rs : List E) (rho beta : E) (i : Nat) (hi : i < 2^rs.length) (g : Triple) :
    scalar (product (gkrWeight (basis rs) rho beta i) g) =
    Algebra.mul ((Algebra.eqTable (rs.map scalar))[i]?.getD 0)
      ((Algebra.mul (scalar (rho^i)) (scalar g.x ^^^ Algebra.mul
        (Algebra.mul (scalar beta) (scalar beta)) (scalar g.z))) ^^^
        Algebra.mul (scalar beta) (scalar g.y)) := by
  rw [gate_weight, s_mul, ← basis_exact _ _ hi]
  have ht : (Algebra.eqTable (rs.map scalar))[i]?.getD 0 =
      scalar ((weights rs)[i]?.getD zero) := by
    rw [← Array.getElem?_toList, ← table_scalar, List.getElem?_map]
    cases (weights rs)[i]? <;> rfl
  rw [ht]
  simp only [s_add, s_mul]

def limbPoly (row : Nat → E) (i : Nat) : Nat :=
  Algebra.poly ((List.range 64).map (fun j => scalar (row (64*i+j)))) 2

theorem memory_scalar (mem : List E) (beta : E) (row : Nat → E) :
    scalar (memoryCost (basis mem) beta row) =
    Algebra.sum ((List.range 18).map fun i =>
      Algebra.mul (Algebra.mul (Algebra.atIndex (mem.map scalar) (i/2))
        (Algebra.mul (Algebra.mul (Algebra.mul (scalar beta) (scalar beta)) (scalar beta))
          (if i%2=0 then 1 else scalar beta))) (limbPoly row i)) := by
  rw [memoryCost, sum_map]
  apply congrArg Algebra.sum
  apply List.map_congr_left
  intro i _
  simp only [s_mul, basis_scalar, limb_scalar, limbPoly]
  split <;> rfl

theorem start_scalar (active bias x y z lo hi beta : E) :
    scalar (active*bias + (x + beta*(y + beta*(z + beta*(lo + beta*hi))))) =
    (Algebra.mul (scalar active) (scalar bias) ^^^
      Algebra.poly [scalar x, scalar y, scalar z, scalar lo, scalar hi] (scalar beta)) := by
  have h : Algebra.mul (scalar beta) 0 = 0 := by
    rw [← s_zero, ← s_mul, mul_zero]
  simp only [s_add, s_mul, Algebra.poly, List.foldr_cons, List.foldr_nil, h, Nat.xor_zero]

end
end FlatTranspose
