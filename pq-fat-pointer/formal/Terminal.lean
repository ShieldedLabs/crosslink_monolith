module

public import LinkSecurity
public import Mathlib.Algebra.MvPolynomial.CommRing

@[expose] public section

/-!
The link verifier reads 32 values, checks a dot product with the first
18 and only then samples five more coordinates. Model those final
challenges as independent uniform field elements. An exact opening of
the resulting evaluation is still required of the commitment scheme.
-/
namespace FatPointer.Terminal
open Wiring MvPolynomial
variable {K : Type} [Field K] {k : ℕ}

def value (a : Fin (2^k) → K) (z : Fin k → K) : K :=
  ∑ i, eqWeight (List.ofFn z) i.val * a i

noncomputable def poly (a : Fin (2^k) → K) : MvPolynomial (Fin k) K :=
  ∑ i, eqWeight ((List.ofFn (id : Fin k → _)).map X) i.val * C (a i)

theorem degree (a : Fin (2^k) → K) :
    (poly a).totalDegree ≤ k := by
  apply totalDegree_finsetSum_le
  intro i _
  apply (totalDegree_mul _ _).trans
  rw [totalDegree_C, Nat.add_zero]
  simpa using weight_degree (K := K) (List.ofFn (id : Fin k → _)) i.val

theorem poly_eval (a : Fin (2^k) → K) (z : Fin k → K) :
    eval z (poly a) = value a z := by
  simp only [poly, map_sum, map_mul, eval_weight, eval_C, value]
  simp [List.map_ofFn]

theorem binding (two : ∀ a : K, a+a = 0) (a b : Fin (2^k) → K)
    (diff : a ≠ b) : poly a - poly b ≠ 0 := by
  intro eq
  apply diff
  funext i
  have h := congrArg (eval (selector k i.val)) (sub_eq_zero.mp eq)
  rw [poly_eval, poly_eval, value, value] at h
  have sel (j : Fin (2^k)) :
      eqWeight (List.ofFn (selector (K := K) k i.val)) j.val =
        if i = j then 1 else 0 := by
    simp only [isolate two _ _ _ i.isLt j.isLt, Fin.val_inj]
  simpa [sel,ite_mul] using h

variable [Fintype K] [DecidableEq K]
theorem collision_count (two : ∀ a : K, a+a = 0) (a b : Fin (2^k) → K)
    (diff : a ≠ b) :
    (Finset.univ.filter fun z : Fin k → K => value a z = value b z).card * Fintype.card K ≤
      k * Fintype.card K ^ k := by
  have hz := schwartz_zippel_totalDegree (binding two a b diff) Finset.univ
  simp only [map_sub, poly_eval, sub_eq_zero, Fintype.piFinset_univ, Finset.card_univ] at hz
  have hd := (totalDegree_sub _ _).trans (max_le (degree a) (degree b))
  have pos : 0 < (Fintype.card K : ℚ≥0) := Nat.cast_pos.mpr Fintype.card_pos
  apply (Nat.cast_le (α := ℚ≥0)).mp
  rw [Nat.cast_mul, Nat.cast_mul, Nat.cast_pow]
  exact (div_le_div_iff₀ (pow_pos pos _) pos).mp
    (hz.trans (div_le_div_of_nonneg_right (Nat.cast_le.mpr hd) bot_le))

open LinkSumcheck

/-- At each possible leaf of the interactive protocol, the true vector
comes from the trace. The sent vector can depend on every previous
challenge. The same linear form checks both. -/
structure Leaf (K : Type) where
  actual : Fin 32 → K
  sent : Fin 32 → K
  weight : Col → K

def target (w : Col → K) (a : Fin 32 → K) : K :=
  dot w (fun j => a (Fin.castLE (by decide : 18 ≤ 32) j))

def wins (l : Leaf K) (s u : K) : ℕ :=
  if target l.weight l.actual = s ∧ target l.weight l.sent = u then
    (Finset.univ.filter fun z : Fin 5 → K => value l.actual z = value l.sent z).card
  else 0

/-- Count all challenges for the sumcheck and the 32-word opening query. -/
def transcripts (h p : List K → K × K) (l : List K → Leaf K) :
    ℕ → List K → K → K → ℕ
  | 0, hist, s, u => wins (l hist) s u
  | k+1, hist, s, u => ∑ t : K, transcripts h p l k (t::hist)
      (step s (h hist) t) (step u (p hist) t)

theorem extend (two : ∀ a : K, a+a = 0)
    (h p : List K → K × K) (l : List K → Leaf K) (k : ℕ) (hist : List K) (s u : K) :
    transcripts h p l k hist s u * Fintype.card K ≤
      paths h p k hist s u * Fintype.card K * Fintype.card K ^ 5 +
      Fintype.card K ^ k * (5 * Fintype.card K ^ 5) := by
  induction k generalizing hist s u with
  | zero =>
    rw [transcripts, wins, paths, pow_zero, one_mul]
    split
    · rename_i checks
      split
      · apply le_trans _ (Nat.le_add_right _ _)
        rw [one_mul,mul_comm (Fintype.card K)]
        apply Nat.mul_le_mul_right
        simpa using (Finset.card_filter_le (Finset.univ : Finset (Fin 5 → K))
          (fun z => value (l hist).actual z = value (l hist).sent z))
      · rename_i diff
        apply le_trans _ (Nat.le_add_left _ _)
        apply collision_count (k := 5) two
        intro same
        exact diff (checks.1.symm.trans ((congrArg (target (l hist).weight) same).trans checks.2))
    · simp
  | succ k ih =>
    rw [transcripts, paths, Finset.sum_mul]
    apply (Finset.sum_le_sum fun t _ => ih (t::hist) _ _).trans
    rw [Finset.sum_add_distrib, ← Finset.sum_mul, ← Finset.sum_mul, Finset.sum_const,
      Finset.card_univ, smul_eq_mul, pow_succ' (Fintype.card K) k]
    exact le_of_eq (by ring)

variable {n d : ℕ}

/-- Combined error with the final query. The commitment is assumed to
open at the true multilinear evaluation. The honest folds must implement
the trace dot product and terminate at the true target. -/
theorem full_size (two : ∀ a : K, a+a = 0) (card : Fintype.card K = 2^192)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d) (bound : d ≤ 20)
    (s : (Fin (d + 18) → K) → K)
    (h p : (Fin (d + 18) → K) → List K → K × K)
    (l : (Fin (d + 18) → K) → List K → Leaf K) :
    (∑ z, transcripts (h z) (p z) (l z) d [] (s z) (s z + aggregate z xs trace)) * 2^192 ≤
      66 * Fintype.card K ^ (d+18) * Fintype.card K ^ d * Fintype.card K ^ 5 := by
  let q := Fintype.card K
  have base := LinkSecurity.full_size two card trace xs unique bad enough bound s h p
  rw [← card] at base
  rw [← card, Finset.sum_mul]
  apply (Finset.sum_le_sum fun z _ => extend two (h z) (p z) (l z) d [] (s z)
    (s z + aggregate z xs trace)).trans
  rw [Finset.sum_add_distrib, ← Finset.sum_mul, ← Finset.sum_mul, Finset.sum_const,
    Finset.card_univ, smul_eq_mul, Fintype.card_fun, Fintype.card_fin]
  apply (Nat.add_le_add_right (Nat.mul_le_mul_right (q^5) base) _).trans
  dsimp [q]
  exact le_of_eq (by ring)

end FatPointer.Terminal
