import Std

/- A finite probability space with integer weights over complete histories.
   miss i is the weight of histories with no useful independent delivery
   through i windows. miss 0 is the total weight before observation.
   Bound the next miss conditionally on *all preceding windows missing*.
   One common denominator avoids any division by an empty event. -/
namespace RecoveryRisk

theorem windows (miss : Nat → Nat) (q d n : Nat)
    (conditional : ∀ i, i < n → miss (i + 1) * d ≤ miss i * q) :
    miss n * d ^ n ≤ miss 0 * q ^ n := by
  induction n with
  | zero => simp
  | succ n ih =>
    have prior := ih (fun i hi => conditional i (by omega))
    calc
      miss (n + 1) * d ^ (n + 1) = miss (n + 1) * d * d ^ n := by
        rw [Nat.pow_succ]; ac_rfl
      _ ≤ miss n * q * d ^ n := Nat.mul_le_mul_right _ (conditional n (by omega))
      _ = miss n * d ^ n * q := by ac_rfl
      _ ≤ miss 0 * q ^ n * q := Nat.mul_le_mul_right _ prior
      _ = miss 0 * q ^ (n + 1) := by rw [Nat.pow_succ, Nat.mul_assoc]

-- Conditional budgets cover possibly overlapping events on the surviving
-- histories. The service term must include outages, absence of honest
-- provenance, rejection, failed authentication and late verification not
-- already covered by either control event.
theorem joint (miss sources groups residual : Nat → Nat)
    (s g f d n : Nat)
    (covered : ∀ i, i < n → miss (i + 1) ≤ sources i + groups i + residual i)
    (sourceBound : ∀ i, i < n → sources i * d ≤ miss i * s)
    (groupBound : ∀ i, i < n → groups i * d ≤ miss i * g)
    (otherBound : ∀ i, i < n → residual i * d ≤ miss i * f) :
    miss n * d ^ n ≤ miss 0 * (s + g + f) ^ n := by
  apply windows
  intro i hi
  apply Nat.le_trans (Nat.mul_le_mul_right d (covered i hi))
  simp only [Nat.add_mul, Nat.mul_add]
  exact Nat.add_le_add (Nat.add_le_add (sourceBound i hi) (groupBound i hi)) (otherBound i hi)

-- A permanently unavailable common source can cause both misses together.
-- Two equally weighted histories: both windows fail or both succeed.
-- Marginal failure one half in each window does not justify one quarter.
example : (1 * 2 ≤ 2 * 1) ∧ ¬ (1 * 2 ≤ 1 * 1) ∧ ¬ (1 * 2 ^ 2 ≤ 2 * 1 ^ 2) := by
  decide

end RecoveryRisk
