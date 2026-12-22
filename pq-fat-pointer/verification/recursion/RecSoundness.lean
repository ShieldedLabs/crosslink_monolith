module

public import RecLinks

/-!
# A local interactive soundness theorem for the recursive link check

Count challenge transcripts for which two final claims coincide. This
is conditional on a single fixed trace and on correct terminal evaluation.
There is no transfer to Fiat–Shamir or to a quantum oracle in this file.
-/

@[expose] public section
namespace RecursiveV3.Interactive
open FatPointer.Wiring FatPointer.LinkSumcheck Batching

variable {K : Type} [Field K] [DecidableEq K] [Fintype K] {n k d : Nat}

abbrev Family (K : Type) (d k : Nat) (A : Type) :=
  (Fin (d+18) → K) → (Fin k → K) → A

abbrev Strategy (K : Type) (d k : Nat) := Family K d k (List K → K × K)

/-- Both strategies observe the entire initial challenge and all earlier
rounds. Each sends its message before seeing the challenge of this round. -/
def accepted (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K)
    (s : Family K d k K) (honest sent : Strategy K d k) :=
  ∑ z, ∑ u, paths (honest z u) (sent z u) d [] (s z u) (s z u + residual trace xs err z u)

def transcripts (q d k : Nat) := q^(d+18) * q^k * q^d

theorem honest (two : ∀ a : K, a+a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K)
    (valid : Correct trace xs err) (s : Family K d k K) (h : Strategy K d k) :
    accepted trace xs err s h h = transcripts (Fintype.card K) d k := by
  simp [accepted, zero two valid, perfect_completeness, transcripts, Nat.mul_assoc]

theorem count (two : ∀ a : K, a+a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (err : Fin k → K)
    (unique : Distinct xs) (enough : n ≤ 2^d) (bad : ¬ Correct trace xs err)
    (s : Family K d k K) (h p : Strategy K d k) :
    accepted trace xs err s h p * Fintype.card K ≤
      (3*d+1) * transcripts (Fintype.card K) d k := by
  let q := Fintype.card K
  have batch := Batching.count two trace xs err unique enough bad
  rw [accepted, Finset.sum_mul]
  calc
    _ ≤ ∑ z, ∑ u, (2*d*q^d +
        (if residual trace xs err z u = 0 then 1 else 0) * q * q^d) := by
      apply Finset.sum_le_sum
      intro z _
      rw [Finset.sum_mul]
      apply Finset.sum_le_sum
      intro u _
      split
      · rw [one_mul, Nat.mul_comm q]
        exact (Nat.mul_le_mul_right q (all_paths _ _ _ _ _ _)).trans (Nat.le_add_left _ _)
      · rename_i nz
        rw [zero_mul, zero_mul, Nat.add_zero]
        apply soundness (two 1)
        simpa using nz
    _ = q^(d+18) * (q^k * (2*d*q^d)) + zeros d trace xs err * q * q^d := by
      simp only [Finset.sum_add_distrib, ← Finset.sum_mul]
      simp [zeros, q, Finset.sum_mul, Nat.mul_assoc]
    _ ≤ q^(d+18) * (q^k * (2*d*q^d)) + ((d+1)*q^(d+18)*q^k) * q^d :=
      Nat.add_le_add_left (Nat.mul_le_mul_right _ batch) _
    _ = _ := by unfold transcripts; dsimp [q]; ring

/-- The premise concerns failure of the direct child relation, before
any conclusion about the underlying signatures. The link argument uses
at most 18 rounds for a supported parent. -/
theorem forest (two : ∀ a : K, a+a = 0) (card : Fintype.card K = 2^192)
    (m : Model K) (rate : Nat) {ss : List FlatSpec.Statement} {ps : List Part}
    {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (trace : Fin (Capacity.active jobs) → Col → K)
    (xs : List (Wire K (Capacity.active jobs))) (red : Reduce m rate ss ps jobs)
    (layout : Links.Represents trace xs jobs ws)
    (cap : Capacity.active jobs ≤ 2^18)
    (bad : ¬ List.Forall₂ (Own m rate) ss ps)
    (s : Family K (Packed.callLog (Capacity.active jobs)) (Links.errors m.basis jobs ws).length K)
    (h p : Strategy K (Packed.callLog (Capacity.active jobs)) (Links.errors m.basis jobs ws).length) :
    accepted trace xs (Links.errors m.basis jobs ws).get s h p * 2^192 ≤
      55 * transcripts (Fintype.card K) (Packed.callLog (Capacity.active jobs))
        (jobs.map Segments.terms).sum := by
  have bound : Packed.callLog (Capacity.active jobs) ≤ 18 :=
    max_le (by decide) (Packed.ceiling_upper cap)
  have fit : Capacity.active jobs ≤ 2^Packed.callLog (Capacity.active jobs) :=
    (Packed.ceiling_lower _).trans (Nat.pow_le_pow_right (by decide) (le_max_right _ _))
  have fail : ¬ Correct trace xs (Links.errors m.basis jobs ws).get :=
    fun ok => bad (Links.direct m rate red layout ok)
  rw [← card]
  have aux := count two trace xs _ layout.2.1 fit fail s h p
  refine aux.trans ?_
  rw [Links.length m.basis jobs ws layout.1]
  exact Nat.mul_le_mul_right _ (by omega)

end RecursiveV3.Interactive
