module

public import RecPacked

/-!
# Disjoint intervals in the forest

The parent uses one sequence of BLAKE3 calls and another sequence of
row-equation coefficients. Keep both sets of offsets and every occurrence
of every job. Public row and column selectors precede these coefficients.
-/

@[expose] public section
namespace RecursiveV3.Segments
open Capacity

structure Size where
  rows : Nat
  checks : Nat
  deriving DecidableEq, Repr

def Size.add (a b : Size) : Size := ⟨a.rows+b.rows, a.checks+b.checks⟩

def zero : Size := ⟨0,0⟩

def sum : List Size → Size
  | [] => zero
  | a::xs => a.add (sum xs)

structure Span where
  start : Size
  len : Size
  deriving DecidableEq, Repr

def Span.stop (a : Span) := a.start.add a.len

def emit : Size → List Size → List Span
  | _, [] => []
  | base, sz::rest => ⟨base,sz⟩ :: emit (base.add sz) rest

theorem all_jobs (base : Size) (xs : List Size) :
    (emit base xs).map Span.len = xs := by
  induction xs generalizing base <;> simp_all [emit]

theorem append (base : Size) (xs ys : List Size) :
    emit base (xs ++ ys) = emit base xs ++ emit (base.add (sum xs)) ys := by
  induction xs generalizing base with
  | nil => simp [emit, zero, Size.add, sum]
  | cons x xs ih => simp [emit, ih, sum, Size.add, Nat.add_assoc]

theorem bounds {base : Size} {xs : List Size} {s : Span} (h : s ∈ emit base xs) :
    base.rows ≤ s.start.rows ∧ s.stop.rows ≤ base.rows + (sum xs).rows ∧
    base.checks ≤ s.start.checks ∧ s.stop.checks ≤ base.checks + (sum xs).checks := by
  induction xs generalizing base with
  | nil => simp [emit] at h
  | cons x xs ih =>
    rcases List.mem_cons.mp h with rfl | tail
    · simp [Span.stop, Size.add, sum]
    · have rest := ih tail
      simp only [sum, Size.add] at rest ⊢
      omega

def Before (a b : Span) := a.stop.rows ≤ b.start.rows ∧ a.stop.checks ≤ b.start.checks

theorem disjoint (base : Size) (xs : List Size) : (emit base xs).Pairwise Before := by
  induction xs generalizing base with
  | nil => exact .nil
  | cons x xs ih =>
    refine List.pairwise_cons.mpr ⟨?_, ih _⟩
    intro a ha
    have h := bounds ha
    exact ⟨h.1, h.2.2.1⟩

theorem separate {a b : Span} (before : Before a b) {i j k l : Nat}
    (row : i < a.len.rows) (check : k < a.len.checks) :
    a.start.rows+i < b.start.rows+j ∧ a.start.checks+k < b.start.checks+l := by
  unfold Before Span.stop Size.add at before
  dsimp only at before
  omega

/-- Neither gaps nor double allocation can be hidden by using zero lengths. -/
theorem coverage (base : Size) (xs : List Size) (i : Nat) :
    ((∃ a ∈ emit base xs, a.start.rows ≤ i ∧ i < a.stop.rows) ↔
      base.rows ≤ i ∧ i < base.rows + (sum xs).rows) ∧
    ((∃ a ∈ emit base xs, a.start.checks ≤ i ∧ i < a.stop.checks) ↔
      base.checks ≤ i ∧ i < base.checks + (sum xs).checks) := by
  induction xs generalizing base with
  | nil => simp [emit, sum, zero]
  | cons x xs ih =>
    obtain ⟨r, c⟩ := ih (base.add x)
    simp only [emit, List.exists_mem_cons_iff, r, c]
    simp only [Span.stop, Size.add, sum]
    omega

variable {K : Type}

def terms : Obligation K → Nat
  | .batch .. => 1
  | .finalRows q _ => q.positions.length

def size (j : Obligation K) := Size.mk (calls j) (terms j)

def blocks (jobs : List (Obligation K)) := emit zero (jobs.map size)

def randoms (jobs : List (Obligation K)) :=
  Packed.callLog (active jobs) + 18 + (jobs.map terms).sum

theorem total (jobs : List (Obligation K)) :
    sum (jobs.map size) = ⟨active jobs, (jobs.map terms).sum⟩ := by
  induction jobs <;> simp_all [sum, Size.add, size, active, zero]

theorem alloc (jobs : List (Obligation K)) :
    (blocks jobs).map Span.len = jobs.map size ∧
    (blocks jobs).Pairwise Before ∧
    ∀ a ∈ blocks jobs, a.stop.rows ≤ active jobs ∧
      Packed.callLog (active jobs) + 18 + a.stop.checks ≤ randoms jobs := by
  refine ⟨all_jobs .., disjoint .., ?_⟩
  intro a ha
  have h := bounds ha
  rw [total] at h
  simp only [zero, Nat.zero_add] at h
  exact ⟨h.2.1, Nat.add_le_add_left h.2.2.2 _⟩

end RecursiveV3.Segments
