module

public import Mathlib.Data.Fintype.Card
public import Mathlib.Data.Fintype.EquivFin
public import Mathlib.Algebra.Group.Basic
public import Mathlib.GroupTheory.OrderOfElement

@[expose] public section

/-!
Schedule refinement for the level-zero WHIR opening guest in
`engine/guest/open_groups.py`. We model an execution of the loops over
exponents, with one distinct query *slot* per sampled query. Several slots
can request the same Merkle position. The guest sorts the slots by position.

Each row reads a predecessor from the link array and writes a fresh link.
The leaf, fold and Merkle checks are arbitrary predicates shared with the
reference execution. This file verifies the scheduling change, assuming
their semantics, the compiler's loop bounds and the VM's single-valued,
non-aliasing memory. It does not prove the WHIR protocol.
-/
namespace FatPointer.WhirRows

/-- Exponents for the outer `mul_range` loop and the inner `unroll` loop.
The inner iteration starts at zero in every group. -/
def groups (start count num : ℕ) : List ℕ :=
  (List.range num).flatMap fun x =>
    (List.range count).map fun i => start + x * count + i

theorem groups_eq (start count num : ℕ) :
    groups start count num = List.range' start (num * count) := by
  induction num with
  | zero => simp [groups]
  | succ num ih =>
    unfold groups at *
    rw [List.range_succ, List.flatMap_append, ih, Nat.succ_mul]
    simp only [List.flatMap_cons, List.flatMap_nil, List.append_nil]
    rw [← List.range'_eq_map_range, List.range'_append_1]

/-- Fourteen rows per group followed by a scalar tail of zero to thirteen rows. -/
def grouped (n : ℕ) : List ℕ :=
  groups 0 14 (n / 14) ++ groups (14 * (n / 14)) 1 (n % 14)

/-- Reference level-zero schedule in `lean/guest/recursion.py`. An odd
number of queries places a singleton *before* the pairs. -/
def paired (n : ℕ) : List ℕ :=
  List.range (n % 2) ++ groups (n % 2) 2 (n / 2)

theorem grouped_eq (n : ℕ) : grouped n = List.range n := by
  unfold grouped
  rw [groups_eq, groups_eq, Nat.mul_one, Nat.mul_comm 14, List.range_eq_range']
  have h := List.range'_append_1 (s := 0) (m := n / 14 * 14) (n := n % 14)
  rw [Nat.zero_add, show n / 14 * 14 + n % 14 = n by omega] at h
  exact h

theorem paired_eq (n : ℕ) : paired n = List.range n := by
  unfold paired
  rw [List.range_eq_range', groups_eq, List.range_eq_range']
  have h := List.range'_append_1 (s := 0) (m := n % 2) (n := n / 2 * 2)
  rw [Nat.zero_add, show n % 2 + n / 2 * 2 = n by omega] at h
  exact h

theorem coverage (n k : ℕ) : k ∈ grouped n ↔ k < n := by
  rw [grouped_eq, List.mem_range]

theorem no_duplicate (n : ℕ) : (grouped n).Nodup := by
  rw [grouped_eq]
  exact List.nodup_range

/-- Both the actual mark expression and the link address expression reduce
to powers at the intended offsets. `base` is the initial link pointer.
This identity covers both the body and the shifted tail. -/
theorem address {G : Type} [CommMonoid G] (base g : G) (start x count i : ℕ) :
    (g ^ x) ^ count * g ^ (start + i) = g ^ (start + x * count + i) ∧
    (base * g ^ start) * (g ^ x) ^ count * g ^ i =
      base * g ^ (start + x * count + i) ∧
    (base * g ^ start) * (g ^ x) ^ count * g ^ i * g =
      base * g ^ (start + x * count + i + 1) := by
  simp only [pow_add, pow_mul, pow_one]
  exact ⟨by ac_rfl, by ac_rfl, by ac_rfl⟩

/-- The first scalar-tail read is exactly the last full-group write, if
both exist. There is no extra sentinel at the boundary. -/
theorem tail_predecessor (n : ℕ) (body : 14 ≤ n) (tail : 0 < n % 14) :
    ((n / 14 - 1) * 14 + 13) + 1 = 14 * (n / 14) ∧ 14 * (n / 14) < n := by
  omega

theorem links_fit (n k : ℕ) (h : k ∈ grouped n) : k + 1 < n + 1 :=
  Nat.succ_lt_succ ((coverage n k).mp h)

variable {n : ℕ} {G R : Type}

/-- The reference marks an odd first query with zero. The paired loop's
marks then start at one. -/
def pairedMark [Monoid G] [Zero G] (g : G) (n k : ℕ) : G :=
  if k < n % 2 then 0 else g ^ (k - n % 2)

/-- Powers of GEN are nonzero on the used indices and do not wrap. This
is the part of the field representation needed for marking query slots. -/
structure Powers [Monoid G] [Zero G] (g : G) (n : ℕ) : Prop where
  nz : ∀ i < n, g ^ i ≠ 0
  distinct : ∀ i < n, ∀ j < n, g ^ i = g ^ j → i = j

theorem Powers.paired_distinct [Monoid G] [Zero G] {g : G}
    (h : Powers g n) :
    Function.Injective (fun i : Fin n => pairedMark g n i.val) := by
  intro i j he
  simp only [pairedMark] at he
  have hi := i.isLt
  have hj := j.isLt
  apply Fin.ext
  split at he <;> split at he
  · omega
  · exact False.elim (h.nz _ (by omega) he.symm)
  · exact False.elim (h.nz _ (by omega) he)
  · have := h.distinct _ (by omega) _ (by omega) he
    omega

/-- Each `open_query` checks the hinted slot is below n, represented by
`Fin n`. The only restriction on the chosen order is what the guest
actually enforces via one immutable Q_MARK cell per slot. -/
def Marks (mark : Fin n → G) (slot : Fin n → Fin n) : Prop :=
  ∃ memory : Fin n → G, ∀ i, memory (slot i) = mark i

theorem marks_iff {mark : Fin n → G} (distinct : Function.Injective mark)
    (slot : Fin n → Fin n) :
    Marks mark slot ↔ Function.Bijective slot := by
  constructor
  · rintro ⟨memory, stored⟩
    have inj : Function.Injective slot := by
      intro i j he
      apply distinct
      rw [← stored i, ← stored j, he]
    exact ⟨inj, Finite.surjective_of_injective inj⟩
  · intro perm
    let e := Equiv.ofBijective slot perm
    exact ⟨fun j => mark (e.symm j), fun i => congrArg mark (e.symm_apply_apply i)⟩

/-- An ungrouped walk starts at the null sentinel, then uses the preceding
walk. An arbitrary relation can check the current opening against its query,
path, fold, tie and previous walk. -/
def before (run : Fin n → R) (k : ℕ) : Option R :=
  if h : 0 < k ∧ k ≤ n then some (run ⟨k - 1, by omega⟩) else none

theorem before_write (run : Fin n → R) (i : Fin n) :
    before run (i.val + 1) = some (run i) := by
  simp [before]

/-- The initial sentinel and every link write force each predecessor read.
In particular, this applies to the first row of the scalar tail. -/
theorem read_predecessor (run : Fin n → R) (link : ℕ → Option R)
    (init : link 0 = none) (write : ∀ i : Fin n, link (i.val + 1) = some (run i))
    (i : Fin n) : link i.val = before run i.val := by
  unfold before
  split
  next h =>
    let prev : Fin n := ⟨i.val - 1, by omega⟩
    have hw := write prev
    rw [show prev.val + 1 = i.val by dsimp [prev]; omega] at hw
    exact hw
  next h =>
    rw [show i.val = 0 by omega, init]

/-- Guest checks in chronological order. The explicit memory witnesses
capture the single-valued mark cells and the predecessor link chain.
A slot is an index in the challenge stream, not a Merkle-tree position. -/
def Accept (schedule : List ℕ) (mark : ℕ → G) (slot : Fin n → Fin n)
    (run : Fin n → R) (check : Fin n → Option R → R → Prop) : Prop :=
  schedule.length = n ∧
  ∃ (memory : Fin n → G) (link : ℕ → Option R), link 0 = none ∧
    ∀ i : Fin n,
      let k := schedule[i.val]?.getD n
      memory (slot i) = mark k ∧
      link (k + 1) = some (run i) ∧
      check (slot i) (link k) (run i)

/-- Ungrouped specification. The slot order is a permutation and each
individual check uses the previous path in that order. -/
def Valid (slot : Fin n → Fin n) (run : Fin n → R)
    (check : Fin n → Option R → R → Prop) : Prop :=
  Function.Bijective slot ∧
  ∀ i : Fin n, check (slot i) (before run i.val) (run i)

theorem schedule_iff {schedule : List ℕ} (hs : schedule = List.range n)
    {mark : ℕ → G} (fresh : Function.Injective (fun i : Fin n => mark i.val))
    (slot : Fin n → Fin n) (run : Fin n → R) (check : Fin n → Option R → R → Prop) :
    Accept schedule mark slot run check ↔ Valid slot run check := by
  have each (i : Fin n) : (List.range n)[i.val]?.getD n = i.val := by
    simp
  simp only [Accept, hs, List.length_range, true_and, each]
  constructor
  · rintro ⟨memory, link, init, cells⟩
    have writes := fun i => (cells i).2.1
    refine ⟨(marks_iff fresh slot).mp ⟨memory, fun i => (cells i).1⟩, ?_⟩
    intro i
    rw [← read_predecessor run link init writes i]
    exact (cells i).2.2
  · rintro ⟨perm, checks⟩
    obtain ⟨memory, stores⟩ := (marks_iff fresh slot).mpr perm
    exact ⟨memory, before run, by simp [before], fun i =>
      ⟨stores i, before_write run i, checks i⟩⟩

variable [Monoid G] [Zero G] {g : G}

/-- Soundness and completeness for the grouped scheduler. -/
theorem grouped_iff (powers : Powers g n) (slot : Fin n → Fin n) (run : Fin n → R)
    (check : Fin n → Option R → R → Prop) :
    Accept (grouped n) (fun k => g ^ k) slot run check ↔ Valid slot run check := by
  apply schedule_iff (grouped_eq n)
  intro i j h
  exact Fin.ext (powers.distinct _ i.isLt _ j.isLt h)

/-- In particular, arbitrary hints cannot omit a challenge, even if two
challenged positions happen to coincide. -/
theorem every_slot_checked (powers : Powers g n)
    {slot : Fin n → Fin n} {run : Fin n → R} {check : Fin n → Option R → R → Prop}
    (h : Accept (grouped n) (fun k => g ^ k) slot run check) (j : Fin n) :
    ∃! i : Fin n, slot i = j ∧ check j (before run i.val) (run i) := by
  obtain ⟨⟨inj, surj⟩, ok⟩ := (grouped_iff powers slot run check).mp h
  obtain ⟨i, hi⟩ := surj j
  exact ⟨i, ⟨hi, hi ▸ ok i⟩, fun k hk => inj (hk.1.trans hi.symm)⟩

/-- Equivalence with the paired reference guest, including the original
odd-count special case and its zero mark. Quantification over arbitrary
step predicates preserves order-dependent checks, not only coverage. -/
theorem grouped_iff_paired (powers : Powers g n) (slot : Fin n → Fin n)
    (run : Fin n → R) (check : Fin n → Option R → R → Prop) :
    Accept (grouped n) (fun k => g ^ k) slot run check ↔
      Accept (paired n) (pairedMark g n) slot run check := by
  rw [grouped_iff powers, schedule_iff (paired_eq n) powers.paired_distinct]

/-- Bridge to the generator specification in leanVM's
`LeanVM.Parameters.Generator`. Its `g_ne_zero` and `orderOf_g` results
are hypotheses here. The two Lean projects use different toolchains. -/
theorem powers_of_order {K : Type} [GroupWithZero K] {gen : K}
    (nz : gen ≠ 0) (order : orderOf gen = 2 ^ 64 - 1)
    (bound : n ≤ 2 ^ 64 - 1) : Powers gen n := by
  refine ⟨fun i _ => pow_ne_zero i nz, ?_⟩
  intro i hi j hj eq
  rw [← order] at bound
  exact pow_injOn_Iio_orderOf (lt_of_lt_of_le hi bound) (lt_of_lt_of_le hj bound) eq

/-- For a nonzero base, all link addresses including the final write
are distinct, provided that the generator covers n + 1 indices. -/
theorem link_addresses {K : Type} [GroupWithZero K] {gen base : K}
    (nz : base ≠ 0) (powers : Powers gen (n + 1)) :
    Function.Injective (fun k : Fin (n + 1) => base * gen ^ k.val) := by
  intro i j h
  exact Fin.ext (powers.distinct _ i.isLt _ j.isLt (mul_left_cancel₀ nz h))

end FatPointer.WhirRows
