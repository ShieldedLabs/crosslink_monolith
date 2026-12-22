module

public import Wiring
public import LinkSumcheck

@[expose] public section

namespace FatPointer.LinkSecurity
open Wiring LinkSumcheck

variable {K : Type} [Field K] [Fintype K] [DecidableEq K] {n d : ℕ}

/-- Both message strategies see the initial row and column challenges and
the entire history of previous rounds. The honest initial sum and the
claim differ by exactly the batched wiring residual in characteristic two. -/
def accepted (trace : Fin n → Col → K) (xs : List (Wire K n))
    (s : (Fin (d + 18) → K) → K)
    (h p : (Fin (d + 18) → K) → List K → K × K) : ℕ :=
  ∑ z, paths (h z) (p z) d [] (s z) (s z + aggregate z xs trace)

omit [Fintype K] [DecidableEq K] in
theorem initial_claim (two : ∀ a : K, a+a = 0) (r : Fin n → K) (c : Col → K)
    (xs : List (Wire K n)) (trace : Fin n → Col → K) :
    (∑ i, dot (trace i) ((dense r c xs).matrix i)) + check r c xs trace =
      (dense r c xs).constant := by
  rw [check, add_left_comm, two, add_zero]

/-- Count accepting transcripts conditional on correct terminal evaluation.
This includes both batching and every adaptive quadratic sumcheck round. -/
theorem interactive (two : ∀ a : K, a+a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d)
    (s : (Fin (d + 18) → K) → K)
    (h p : (Fin (d + 18) → K) → List K → K × K) :
    accepted trace xs s h p * Fintype.card K ≤
      (3*d+1) * Fintype.card K ^ (d+18) * Fintype.card K ^ d := by
  let q := Fintype.card K
  let E := Finset.univ.filter fun z : Fin (d+18) → K => aggregate z xs trace = 0
  have batch : E.card * q ≤ (d+1) * q^(d+18) := batching_count two trace xs unique bad enough
  rw [accepted, Finset.sum_mul]
  calc
    _ ≤ ∑ z : Fin (d+18) → K, (2*d*q^d + if aggregate z xs trace = 0 then q^d*q else 0) := by
      apply Finset.sum_le_sum
      intro z _
      split
      · exact (Nat.mul_le_mul_right _ (all_paths _ _ _ _ _ _)).trans (Nat.le_add_left _ _)
      · rename_i nz
        rw [Nat.add_zero]
        apply soundness (two 1)
        simpa using nz
    _ = q^(d+18)*(2*d*q^d) + E.card*(q^d*q) := by
      rw [Finset.sum_add_distrib, ← Finset.sum_filter, Finset.sum_const, Finset.sum_const]
      simp [E,q]
    _ = q^(d+18)*(2*d*q^d) + E.card*q*q^d := by ring
    _ ≤ q^(d+18)*(2*d*q^d) + (d+1)*q^(d+18)*q^d :=
      Nat.add_le_add_left (Nat.mul_le_mul_right _ batch) _
    _ = _ := by dsimp [q]; ring

theorem full_size (two : ∀ a : K, a+a = 0) (card : Fintype.card K = 2^192)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d) (bound : d ≤ 20)
    (s : (Fin (d + 18) → K) → K)
    (h p : (Fin (d + 18) → K) → List K → K × K) :
    accepted trace xs s h p * 2^192 ≤
      61 * Fintype.card K ^ (d+18) * Fintype.card K ^ d := by
  rw [← card]
  exact (interactive two trace xs unique bad enough s h p).trans
    (Nat.mul_le_mul_right _ (Nat.mul_le_mul_right _ (by omega)))

end FatPointer.LinkSecurity
