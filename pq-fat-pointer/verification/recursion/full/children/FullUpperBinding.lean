module
public import Mathlib.Algebra.BigOperators.Ring.Finset
public import Mathlib.Algebra.BigOperators.Group.Finset.Sigma
public import Mathlib.Data.List.Pairwise
public import Mathlib.Tactic.Ring

/-! The full parent's four upper BLAKE3 output words live in the
    arithmetic lane. The Rust accumulator adds their equality-table
    weights to the corresponding committed offsets. -/
@[expose] public section
namespace Compact.Full.Upper

open scoped BigOperators

inductive Allocation
  | auxiliary (words : Nat)
  | compression

def upperOffsets : Nat → List Allocation → List Nat
  | _, [] => []
  | i, .auxiliary n :: rest => upperOffsets (i+n) rest
  | i, .compression :: rest => i :: upperOffsets (i+4) rest

def finalOffset (i : Nat) (moves : List Allocation) : Nat :=
  moves.foldl (fun p m => p + match m with | .auxiliary n => n | .compression => 4) i

private theorem final_ge (i : Nat) (moves : List Allocation) : i ≤ finalOffset i moves := by
  induction moves generalizing i with
  | nil => exact le_rfl
  | cons m rest ih =>
    cases m with
    | auxiliary n => exact (Nat.le_add_right i n).trans (ih (i+n))
    | compression => exact (Nat.le_add_right i 4).trans (ih (i+4))

theorem no_alias (i : Nat) (moves : List Allocation) :
    (∀ k ∈ upperOffsets i moves, i ≤ k ∧ k+4 ≤ finalOffset i moves) ∧
    (upperOffsets i moves).Pairwise (fun first next => first+4 ≤ next) := by
  induction moves generalizing i with
  | nil => simp [upperOffsets]
  | cons step rest ih =>
    cases step with
    | auxiliary n =>
      obtain ⟨within,distinct⟩ := ih (i+n)
      refine ⟨fun k h => ?_,distinct⟩
      obtain ⟨lower,upper⟩ := within k h
      exact ⟨by omega,upper⟩
    | compression =>
      obtain ⟨within,distinct⟩ := ih (i+4)
      refine ⟨?_,List.pairwise_cons.mpr ⟨fun k h => (within k h).1,distinct⟩⟩
      intro k h
      rcases List.mem_cons.mp h with h|h
      · subst k
        exact ⟨le_rfl,final_ge (i+4) rest⟩
      · have bound := within k h
        exact ⟨by omega,bound.2⟩

theorem child_bands {leftWidth rightWidth : Nat} {left right : List Nat}
    (l : ∀ k ∈ left, k+4 ≤ leftWidth) (r : ∀ k ∈ right, k+4 ≤ rightWidth) :
    (∀ k ∈ right.map (leftWidth+·), leftWidth ≤ k ∧ k+4 ≤ leftWidth+rightWidth) ∧
    ∀ x ∈ left, ∀ y ∈ right.map (leftWidth+·), x+4 ≤ y := by
  have moved : ∀ k ∈ right.map (leftWidth+·), leftWidth ≤ k ∧ k+4 ≤ leftWidth+rightWidth := by
    intro k h
    obtain ⟨j,jm,rfl⟩ := List.mem_map.mp h
    have := r j jm
    omega
  exact ⟨moved,fun x hx y hy => (l x hx).trans (moved y hy).1⟩

section Projection
variable {F : Type} [CommSemiring F] {calls width : Nat}

def project (slot : Fin calls → Fin 4 → Fin width) (p : Fin calls → F)
    (words : Fin width → F) (j : Fin 4) : F :=
  ∑ i, p i * words (slot i j)

def scatter (slot : Fin calls → Fin 4 → Fin width) (p : Fin calls → F)
    (delta : Fin 4 → F) (k : Fin width) : F :=
  ∑ i, ∑ j, if slot i j = k then p i * delta j else 0

/-- The same identity holds for repeated indices because the accumulator
    adds every term. Slot validity and allocation separation are explicit
    requirements of the layout. -/
theorem bind_upper (slot : Fin calls → Fin 4 → Fin width)
    (p : Fin calls → F) (delta : Fin 4 → F) (words : Fin width → F) :
    ∑ k, scatter slot p delta k * words k =
      ∑ j, project slot p words j * delta j := by
  simp only [scatter,project,Finset.sum_mul]
  rw [Finset.sum_comm]
  conv_lhs => arg 2; ext i; rw [Finset.sum_comm]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro j _
  apply Finset.sum_congr rfl
  intro i _
  rw [Finset.sum_eq_single (slot i j)]
  · simp
    ring
  · intro k _ different
    simp [Ne.symm different]
  · simp

end Projection
end Compact.Full.Upper
