module

public import RecWalk
public import RecSchedule

/-!
# The size of the modeled sparse forest

Every internal call belongs to the next frontier of distinct positions.
The upper bounds pessimistically allow every path to remain separate and
every internal call to need a sibling. Relating the actual transcript
cursors and allocations to these counts is a separate implementation task.
-/

@[expose] public section
namespace RecursiveV3.Capacity
open Sparse Circuit Schedule

def nodes : Nat → List Nat → Nat
  | 0, _ => 0
  | d+1, qs => (parents qs).toFinset.card + nodes d (parents qs)

theorem parent_card (qs : List Nat) :
    (parents qs).toFinset.card ≤ qs.toFinset.card := by
  have eq : (parents qs).toFinset = qs.toFinset.image (· / 2) := by
    ext j
    simp [parent_mem]
  rw [eq]
  exact Finset.card_image_le

theorem node_bound (d : Nat) (qs : List Nat) : nodes d qs ≤ d * qs.toFinset.card := by
  induction d generalizing qs with
  | zero => simp [nodes]
  | succ d ih =>
    rw [nodes, Nat.succ_mul, Nat.add_comm]
    exact Nat.add_le_add ((ih _).trans (Nat.mul_le_mul_left _ (parent_card qs))) (parent_card qs)

variable {K : Type}

def query : Obligation K → Query K
  | .batch q _ _ => q
  | .finalRows q _ => q

def calls (j : Obligation K) : Nat :=
  let q := query j
  (q.kind.blocks - q.skip) * q.positions.toFinset.card + nodes q.depth q.positions

def openingBudget (j : Obligation K) : Nat :=
  let q := query j
  8 * q.used * q.positions.toFinset.card + 32 * nodes q.depth q.positions

def active (jobs : List (Obligation K)) := (jobs.map calls).sum
def pathBudget (jobs : List (Obligation K)) := (jobs.map openingBudget).sum
def requests (jobs : List (Obligation K)) := jobs.map fun j => (query j).positions.length

/-- This is a requirement on the public walk. It is checked separately
from correctness of the random query generation. -/
def Scheduled (rate mu : Nat) (jobs : List (Obligation K)) : Prop :=
  requests jobs = counts rate mu ∧
  ∀ i : Fin jobs.length, let q := query (jobs.get i)
    q.Shape ∧ q.depth = depth rate mu i.val ∧
    q.kind = (if i.val = 0 then Kind.initial else Kind.subsequent)

theorem one_bound (j : Obligation K) (s : (query j).Shape) (d : (query j).depth ≤ 28) :
    calls j ≤ 36 * (query j).positions.length ∧
    openingBudget j ≤ 1408 * (query j).positions.length ∧
    ((query j).positions.length > 0 → 0 < calls j) := by
  generalize eq : query j = q at s d ⊢
  unfold calls openingBudget
  rw [eq]
  have b : q.kind.blocks ≤ 8 ∧ 0 < q.kind.blocks := by cases q.kind <;> decide
  have card := List.toFinset_card_le q.positions
  have n := (node_bound q.depth q.positions).trans (Nat.mul_le_mul d card)
  have blocks := Nat.mul_le_mul
    (show q.kind.blocks - q.skip ≤ 8 by omega) card
  have words := Nat.mul_le_mul
    (show 8 * q.used ≤ 512 by have h := s.2.1; omega) card
  have left : 0 < q.kind.blocks - q.skip := by
    have h := s.1
    unfold Query.skip Query.padding
    omega
  refine ⟨by dsimp; omega, by dsimp; omega, ?_⟩
  intro h
  obtain ⟨i, hi⟩ := List.length_pos_iff_exists_mem.mp h
  have nonempty : 0 < q.positions.toFinset.card :=
    Finset.card_pos.mpr ⟨i, List.mem_toFinset.mpr hi⟩
  exact Nat.add_pos_left (Nat.mul_pos left nonempty) _

private theorem total_bound (jobs : List (Obligation K))
    (all : ∀ j ∈ jobs, (query j).Shape ∧ (query j).depth ≤ 28) :
    active jobs ≤ 36 * (requests jobs).sum ∧ pathBudget jobs ≤ 1408 * (requests jobs).sum ∧
    (0 < (requests jobs).sum → 0 < active jobs) := by
  induction jobs with
  | nil => simp [active, requests, pathBudget]
  | cons j js ih =>
    obtain ⟨⟨s, d⟩, rest⟩ := List.forall_mem_cons.mp all
    have a := one_bound j s d
    have b := ih rest
    change calls j + active js ≤ 36 * ((query j).positions.length + (requests js).sum) ∧
      openingBudget j + pathBudget js ≤ 1408 * ((query j).positions.length + (requests js).sum) ∧
      (0 < (query j).positions.length + (requests js).sum → 0 < calls j + active js)
    omega

theorem child_bound {rate mu : Nat} {jobs : List (Obligation K)} (h : Allowed rate mu)
    (scheduled : Scheduled rate mu jobs) :
    0 < active jobs ∧ active jobs ≤ 13284 ∧ pathBudget jobs ≤ 519552 := by
  have all : ∀ j ∈ jobs, (query j).Shape ∧ (query j).depth ≤ 28 := by
    rw [List.forall_mem_iff_get]
    intro i
    obtain ⟨shape, d, _⟩ := scheduled.2 i
    exact ⟨shape, d.symm ▸ depth_bound h i.val⟩
  have bound := total_bound jobs all
  rw [scheduled.1] at bound
  have count := ladder h
  unfold FitsTable at count
  omega

/-- Sufficient room for a full flat opening, conditional on the public
prefix and on a serialization consuming at most the stated path budget. -/
theorem child_fits {rate mu : Nat} {jobs : List (Obligation K)} (h : Allowed rate mu)
    (scheduled : Scheduled rate mu jobs) (pre paths : FlatSpec.Bytes)
    (short : pre.length ≤ 529024) (bytes : paths.length ≤ pathBudget jobs) :
    (pre ++ paths).length ≤ cap := by
  have b := (child_bound h scheduled).2.2
  rw [List.length_append, cap]
  omega

theorem forest_bound {rate mu : Nat} (h : Allowed rate mu)
    (children : List (List (Obligation K))) (lo : 2 ≤ children.length)
    (hi : children.length ≤ 8) (scheduled : ∀ jobs ∈ children, Scheduled rate mu jobs) :
    1 ≤ active children.flatten ∧ active children.flatten ≤ 106272 ∧
    active children.flatten ≤ 2^18 := by
  have limit (cs : List (List (Obligation K))) (s : ∀ jobs ∈ cs, Scheduled rate mu jobs) :
      cs.length ≤ active cs.flatten ∧ active cs.flatten ≤ 13284 * cs.length := by
    induction cs with
    | nil => simp [active]
    | cons x xs ih =>
      obtain ⟨sx, sxs⟩ := List.forall_mem_cons.mp s
      have a := child_bound h sx
      have b := ih sxs
      have e : active (x :: xs).flatten = active x + active xs.flatten := by
        rw [List.flatten_cons, active, List.map_append, List.sum_append]; rfl
      rw [e, List.length_cons]
      omega
  have b := limit children scheduled
  omega

end RecursiveV3.Capacity
