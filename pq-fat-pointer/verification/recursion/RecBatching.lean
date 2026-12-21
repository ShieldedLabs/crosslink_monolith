module

public import LinkSecurity
public import RecSegments

/-!
# The extra equations in the interactive recursive link check

The row and column selectors batch the physical wiring. Independent
coefficients then batch the WHIR equations. All errors refer to one
fixed trace chosen before these challenges. Counting uniform challenges
does not establish the security of the noninteractive protocol.
-/

@[expose] public section
namespace RecursiveV3.Batching
open FatPointer.Wiring

variable {K : Type} [Field K] {k n d : Nat}

def linear (u err : Fin k → K) : K := ∑ i, u i * err i

def shift (i : Fin k) (u : Fin k → K) (t : K) : Fin k → K :=
  fun j => u j + if i = j then t else 0

theorem shifted (i : Fin k) (u err : Fin k → K) (t : K) :
    linear (shift i u t) err = linear u err + t * err i := by
  simp [linear, shift, add_mul, Finset.sum_add_distrib, ite_mul]

/-- Two independent families of challenges. A different coefficient is
drawn for each final opening, including repetitions. -/
def residual (trace : Fin n → Col → K) (xs : List (Wire K n))
    (err : Fin k → K) (z : Fin (d+18) → K) (u : Fin k → K) : K :=
  aggregate z xs trace + linear u err

def Correct (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K) : Prop :=
  Satisfies xs trace ∧ ∀ i, err i = 0

theorem zero (two : ∀ a : K, a+a = 0)
    {trace : Fin n → Col → K} {xs : List (Wire K n)} {err : Fin k → K}
    (ok : Correct trace xs err) (z : Fin (d+18) → K) (u : Fin k → K) :
    residual trace xs err z u = 0 := by
  simp [residual, aggregate, complete two xs trace ok.1, linear, ok.2]

variable [DecidableEq K] [Fintype K]

/-- If a single residual is nonzero, all other challenges can be fixed
arbitrarily. At most one value of its coefficient can pass. The injection
counts the entire set without a division or independence between errors. -/
theorem affine (base : K) (err : Fin k → K) (i : Fin k) (bad : err i ≠ 0) :
    (∑ u : Fin k → K, if base + linear u err = 0 then 1 else 0) * Fintype.card K ≤
      Fintype.card K ^ k := by
  let pass (u : Fin k → K) := base + linear u err = 0
  let translate : {u // pass u} × K → Fin k → K := fun p => shift i p.1.val p.2
  have inj : Function.Injective translate := by
    rintro ⟨⟨u, a⟩, x⟩ ⟨⟨v, b⟩, y⟩ eq
    change shift i u x = shift i v y at eq
    have e := congrArg (fun w => base + linear w err) eq
    unfold pass at a b
    rw [shifted, shifted, ← add_assoc, ← add_assoc, a, b, zero_add, zero_add] at e
    have xy := mul_right_cancel₀ bad e
    subst y
    have uv : u = v := by
      funext j
      exact add_right_cancel (congrFun eq j)
    subst v
    rfl
  have h := Fintype.card_le_of_injective translate inj
  rw [Fintype.card_prod, Fintype.card_subtype, Finset.card_filter, Fintype.card_fun,
    Fintype.card_fin] at h
  exact h

def zeros (d : Nat) (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K) :=
  ∑ z : Fin (d+18) → K, ∑ u : Fin k → K, if residual trace xs err z u = 0 then 1 else 0

/-- Uniform challenge count for a fixed incorrect instance. No loss
linear in the number of separately weighted WHIR equations. -/
theorem count (two : ∀ a : K, a+a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K)
    (unique : Distinct xs) (enough : n ≤ 2^d) (bad : ¬ Correct trace xs err) :
    zeros d trace xs err * Fintype.card K ≤
      (d+1) * Fintype.card K ^ (d+18) * Fintype.card K ^ k := by
  let q := Fintype.card K
  by_cases clean : ∀ i, err i = 0
  · have wrong : ¬ Satisfies xs trace := fun h => bad ⟨h, clean⟩
    have h := batching_count two trace xs unique wrong enough
    rw [Finset.card_filter] at h
    have e : zeros d trace xs err =
        (∑ z : Fin (d+18) → K, if aggregate z xs trace = 0 then 1 else 0) * q^k := by
      unfold zeros
      rw [Finset.sum_mul]
      apply Finset.sum_congr rfl
      intro z _
      simp [residual, linear, clean, q, mul_comm]
    rw [e, Nat.mul_right_comm]
    exact Nat.mul_le_mul_right _ h
  · obtain ⟨i, hi⟩ := not_forall.mp clean
    rw [zeros, Finset.sum_mul]
    calc
      _ ≤ ∑ _ : Fin (d+18) → K, q^k :=
        Finset.sum_le_sum fun z _ => affine (aggregate z xs trace) err i hi
      _ = q^(d+18) * q^k := by simp [q]
      _ ≤ (d+1)*q^(d+18)*q^k :=
        Nat.mul_le_mul_right _ (Nat.le_mul_of_pos_left _ (by omega))

end RecursiveV3.Batching
