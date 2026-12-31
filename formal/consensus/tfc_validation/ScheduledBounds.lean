import Std

namespace ScheduledBounds

/-- The height fields of the ordered Slash Forks ZIP rule set. A missing
certificate height represents ∞, so that rule belongs to no TFC. -/
structure Schedule (n : Nat) where
  activation : Fin n → Nat
  certificate : Fin n → Option Nat
  sf3 : ∀ i j, i < j → activation i < activation j
  sf4 : ∀ i j h k, i < j → certificate i = some h → certificate j = some k → h ≤ k

variable {n : Nat} (s : Schedule n)

def activationsAt (h : Nat) : List Nat :=
  ((List.finRange n).filter fun i => s.certificate i == some h).map s.activation

/-- TF2 selects the maximum scheduled activation. TF3 carries the previous
bound when no rule is scheduled. Before genesis the parent bound is zero. -/
def boundAfter : Nat → Nat
  | 0 => 0
  | h + 1 => ((activationsAt s h).max?).getD (boundAfter h)

private theorem earlier_activation {h k a b : Nat} (hk : h < k)
    (ha : a ∈ activationsAt s h) (hb : b ∈ activationsAt s k) : a < b := by
  obtain ⟨i, hi, rfl⟩ := List.mem_map.mp ha
  obtain ⟨j, hj, rfl⟩ := List.mem_map.mp hb
  have ci : s.certificate i = some h := by simpa using (List.mem_filter.mp hi).2
  have cj : s.certificate j = some k := by simpa using (List.mem_filter.mp hj).2
  apply s.sf3
  by_cases forward : i.val < j.val
  · exact forward
  · have opposite : j.val ≤ i.val := by omega
    rcases Nat.eq_or_lt_of_le opposite with eq | lt
    · have same : j = i := Fin.ext eq
      subst j
      have equalHeight := Option.some.inj (ci.symm.trans cj)
      omega
    · have backwards := s.sf4 j i k h lt cj ci
      omega

private theorem bound_origin (blocks : Nat) :
    boundAfter s blocks = 0 ∨ ∃ h < blocks, boundAfter s blocks ∈ activationsAt s h := by
  induction blocks with
  | zero => exact Or.inl rfl
  | succ h ih =>
    cases maximum : (activationsAt s h).max? with
    | some m =>
      right
      exact ⟨h, Nat.lt_succ_self h, by simpa [boundAfter, maximum] using List.max?_mem maximum⟩
    | none =>
      simp only [boundAfter, maximum, Option.getD_none]
      rcases ih with zero | ⟨k, earlier, member⟩
      · exact Or.inl zero
      · exact Or.inr ⟨k, by omega, member⟩

/-- At every next BFT height the bound is at least its parent's. This follows
from the fixed schedule and max/carry construction without assuming the check. -/
theorem parentBound (h : Nat) : boundAfter s h ≤ boundAfter s (h + 1) := by
  cases maximum : (activationsAt s h).max? with
  | none => simp [boundAfter, maximum]
  | some m =>
    simp only [boundAfter, maximum, Option.getD_some]
    rcases bound_origin s h with zero | ⟨k, earlier, member⟩
    · omega
    · exact Nat.le_of_lt (earlier_activation s earlier member (List.max?_mem maximum))

theorem monotonePrefix {first last : Nat} (h : first ≤ last) :
    boundAfter s first ≤ boundAfter s last := by
  induction h with
  | refl => exact Nat.le_refl _
  | step _ ih => exact Nat.le_trans ih (parentBound s _)

/-- A PoW height meets TF4 exactly when all activations carried by the cited
prefix have been reached, including every earlier TFC and same-height rule. -/
theorem citationEligible {blocks powHeight : Nat} :
    boundAfter s blocks ≤ powHeight ↔
      ∀ h < blocks, ∀ a ∈ activationsAt s h, a ≤ powHeight := by
  constructor
  · intro eligible h earlier a member
    have here : a ≤ boundAfter s (h + 1) := List.le_max?_getD_of_mem member
    exact Nat.le_trans here (Nat.le_trans (monotonePrefix s earlier) eligible)
  · intro reached
    rcases bound_origin s blocks with zero | ⟨h, earlier, member⟩
    · omega
    · exact reached h earlier _ member

/-- A concrete schedule exercises an empty BFT height, two rules sharing
    a height, a later rule, and a PoW-only rule. -/
private def exampleSchedule : Schedule 4 where
  activation i := 150 * (i.val + 1)
  certificate i := if i.val = 3 then none else some (1 + i.val / 2)
  sf3 := by intro i j h; change i.val < j.val at h; omega
  sf4 := by
    intro i j h k lt ci cj
    change i.val < j.val at lt
    simp_all <;> omega

example : (List.range 5).map (boundAfter exampleSchedule) = [0, 0, 300, 450, 450] := by decide

#print axioms parentBound
#print axioms monotonePrefix
#print axioms citationEligible
end ScheduledBounds
