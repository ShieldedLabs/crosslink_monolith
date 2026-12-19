module

public import LinkSumcheck
public import PackedIO
public import Mathlib.Logic.Equiv.Fin.Basic

@[expose] public section

/-! Algebra for packed differences and the factored selector in
native-blake3/src/sumcheck.rs. A key represents two four-bit patterns.
An entry holds the product of their two multilinear evaluations.
The layout of the bits inside the machine word is checked separately
against a direct evaluator in the Rust tests. -/
namespace FatPointer.Buckets
open LinkSumcheck
variable {K I : Type} [Field K] [Fintype I]

def histogram (w : I → K) (key : I → Fin 256) (j : Fin 256) : K :=
  ∑ i, if key i = j then w i else 0

def lookup (w : I → K) (key : I → Fin 256) (table : Fin 256 → K) : K :=
  ∑ j, histogram w key j * table j

/-- Weight accumulation followed by a table dot product is exact,
including repeated keys and arbitrary weights. -/
theorem lookup_eq (w : I → K) (key : I → Fin 256) (table : Fin 256 → K) :
    lookup w key table = ∑ i, w i * table (key i) := by
  simp only [lookup, histogram, Finset.sum_mul, ite_mul, zero_mul]
  rw [Finset.sum_comm]
  simp

/-- The three lookup keys denote the low nibble, high nibble and
their bitwise XOR in both operands. In the binary field the third
evaluation is the sum of the other two for each operand. -/
theorem byte_round (two : (1 : K)+1 = 0)
    (a b x y w : I → K) (lo hi mix : I → Fin 256) (table : Fin 256 → K)
    (low : ∀ i, table (lo i) = a i * x i)
    (high : ∀ i, table (hi i) = b i * y i)
    (mixed : ∀ i, table (mix i) = (a i+b i) * (x i+y i)) (t : K) :
    let l := lookup w lo table
    let h := lookup w hi table
    let m := lookup w mix table
    l + t*(l + h + (1+t)*m) =
      ∑ i, w i * ((a i+t*(a i+b i))*(x i+t*(x i+y i))) := by
  simp only [lookup_eq, low, high, mixed, Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro i _
  rw [← fold_product two]
  unfold step
  ring

/-- Each of the three coefficient sums can use one low-coordinate
table per tile. The flattened index is the low position plus the tile
number times the tile size. This includes the one-tile case. -/
theorem factored_coefficient {b g : ℕ} (low : Fin b → K) (high : List K)
    (v : Fin (g * 2^b) → K) :
    (∑ i : Fin g, Wiring.eqWeight high i.val *
      ∑ j : Fin (2^b), Wiring.eqWeight (List.ofFn low) j.val *
        v (finProdFinEquiv (i, j))) =
    ∑ k, Wiring.eqWeight (List.ofFn low ++ high) k.val * v k := by
  rw [← Equiv.sum_comp finProdFinEquiv, Fintype.sum_prod_type]
  apply Finset.sum_congr rfl
  intro i _
  rw [Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro j _
  have index : (finProdFinEquiv (i, j)).val = i.val * 2^b + j.val := by
    rw [finProdFinEquiv_apply_val, Nat.mul_comm, Nat.add_comm]
  rw [index, PackedIO.offset, mul_assoc]

/-- Hoisting the polar factor out of the per-pair fold preserves
the evaluation of the quadratic, including the zero first row. -/
theorem fold_value (a b d t : K) :
    a + t * (a + b) + t * (1 + t) * d = a + t * (a + b + (1 + t) * d) := by
  ring

end FatPointer.Buckets
