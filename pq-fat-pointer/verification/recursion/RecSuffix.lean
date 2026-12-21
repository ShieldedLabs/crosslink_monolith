module

public import RecBundle
public import RecOpenings

/-!
# Rebuilding the back of a standalone child

Given satisfying openings, construct the actual byte suffix. The
public dimensions suffice to read back all tokens with exactly the
original prefix left. This narrows the required bridge to the native
flat verifier. It is not an algorithm for obtaining secret openings
from a public parent.
-/

@[expose] public section
namespace RecursiveV3.Suffix
open FlatSpec Capacity Openings Circuit Sparse Schedule

/-- Coordinates use the same remaining-depth index as Sparse.Advice.
Depth zero has no sibling tokens. -/
def sides : Nat → List Nat → List (Nat × Nat)
  | 0, _ => []
  | d+1, qs => (holes qs).map (d, ·) ++ sides d (parents qs)

theorem sides_bound (d : Nat) (qs : List Nat) : (sides d qs).length ≤ nodes d qs := by
  induction d generalizing qs with
  | zero => exact le_rfl
  | succ d ih =>
    rw [sides, List.length_append, List.length_map, nodes]
    exact Nat.add_le_add (holes_bound qs) (ih _)

theorem sides_lower {d : Nat} {qs : List Nat} {a : Nat × Nat}
    (h : a ∈ sides d qs) : a.1 < d := by
  induction d generalizing qs with
  | zero => simp [sides] at h
  | succ d ih =>
    rcases List.mem_append.mp h with here | below
    · obtain ⟨i, _, rfl⟩ := List.mem_map.mp here
      exact Nat.lt_succ_self _
    · exact Nat.lt_succ_of_lt (ih below)

theorem sides_step (d : Nat) (qs : List Nat) (i : Nat) :
    (d,i) ∈ sides (d+1) qs ↔ i/2 ∈ parents qs ∧ i ∉ qs := by
  have miss : (d,i) ∉ sides d (parents qs) := fun h => Nat.lt_irrefl d (sides_lower h)
  simp [sides, miss, holes_mem]

variable {K : Type}

/-- The shape is public, even when no opening witness is available. -/
def sizesOf (q : Query K) :=
  List.replicate q.positions.toFinset.card (8*q.used) ++
    List.replicate (sides q.depth q.positions).length 32

def data (q : Query K) (w : Circuit.Witness) : List Bytes :=
  (order q.positions).map (fun p => rowBytes q (w.rows p)) ++
  (sides q.depth q.positions).map fun a => digestBytes (w.missing a.1 a.2)

private theorem uniform {A : Type} (xs : List A) (f : A → Bytes) (k : Nat)
    (h : ∀ x ∈ xs, (f x).length = k) :
    (xs.map f).map List.length = List.replicate xs.length k := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    obtain ⟨len, rest⟩ := List.forall_mem_cons.mp h
    rw [List.map_cons, List.map_cons, List.length_cons, List.replicate_succ, len, ih rest]

theorem level_sizes {q : Query K} {w : Circuit.Witness} (ok : Gates q w) :
    (data q w).map List.length = sizesOf q := by
  obtain ⟨shape, full, _⟩ := (gates_iff ..).mp ok
  rw [data, List.map_append,
    uniform (order q.positions) _ (8*q.used)
      (fun p h => row_size shape (full p (order_mem.mp h))),
    uniform (sides q.depth q.positions) _ 32 (fun _ _ => digest_size _),
    order_length, sizesOf]

theorem level_budget (job : Obligation K) : (sizesOf (query job)).sum ≤ openingBudget job := by
  let q := query job
  have sib := Nat.mul_le_mul_left 32 (sides_bound q.depth q.positions)
  change (sizesOf q).sum ≤ 8*q.used*q.positions.toFinset.card + 32*nodes q.depth q.positions
  simp only [sizesOf, List.sum_append, List.sum_replicate, smul_eq_mul]
  rw [Nat.mul_comm _ (8*q.used), Nat.mul_comm _ 32]
  exact Nat.add_le_add_left sib _

def widths (jobs : List (Obligation K)) :=
  jobs.flatMap fun job => sizesOf (query job)

def chunks (jobs : List (Obligation K)) (ws : List Circuit.Witness) : List Bytes :=
  (jobs.zipWith (fun job w => data (query job) w) ws).flatten

def encode (jobs : List (Obligation K)) (ws : List Circuit.Witness) :=
  Tokens.pack (chunks jobs ws)

theorem budget (jobs : List (Obligation K)) : (widths jobs).sum ≤ pathBudget jobs := by
  induction jobs with
  | nil => exact le_rfl
  | cons j js ih =>
    simp only [widths, List.flatMap_cons, List.sum_append, pathBudget, List.map_cons,
      List.sum_cons]
    exact Nat.add_le_add (level_budget j) ih

variable [Field K]

theorem shapes {b : Basis K} {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (ok : List.Forall₂ (Enforce b) jobs ws) :
    (chunks jobs ws).map List.length = widths jobs := by
  induction ok with
  | nil => rfl
  | @cons job w js tail a _ ih =>
    have g : Gates (query job) w := by cases job <;> exact a.1
    change (data (query job) w ++ chunks js tail).map List.length =
      sizesOf (query job) ++ widths js
    rw [List.map_append, level_sizes g, ih]

/-- Exact public readback, including a size bound for this particular
opening. No probabilistic or representation assumption is needed. -/
theorem rebuild {b : Basis K} {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (ok : List.Forall₂ (Enforce b) jobs ws) (pre : Bytes) :
    Tokens.read (widths jobs) (pre ++ encode jobs ws) = some (chunks jobs ws, pre) ∧
    (encode jobs ws).length ≤ pathBudget jobs := by
  refine ⟨(Tokens.read_iff ..).mpr ⟨shapes ok, rfl⟩, ?_⟩
  rw [encode, Tokens.size, shapes ok]
  exact budget jobs

/-- The prover's hidden material is still required. The constructed
suffix fits the current flat cap whenever the public prefix fits the
complement of the conservative worst-case budget. -/
theorem complete (m : Model K) (rate mu : Nat) (s : Statement) (p : Part)
    (profile : Allowed rate mu) (short : p.reduction.length ≤ 529024)
    (dims : Follows m rate mu [s]) (direct : Own m rate s p) :
    ∃ vs jobs ws, p.scalars = cells m.scalar vs ∧
      defer (m.replay rate s p.reduction) vs = some jobs ∧
      List.Forall₂ (Enforce m.basis) jobs ws ∧
      standalone m.basis (m.replay rate s p.reduction) ws ∧
      Tokens.read (widths jobs) (p.reduction ++ encode jobs ws) =
        some (chunks jobs ws, p.reduction) ∧
      (p.reduction ++ encode jobs ws).length ≤ cap := by
  obtain ⟨ws, direct, values⟩ := direct
  let vs := collect m.basis (m.replay rate s p.reduction) ws
  obtain ⟨jobs, d, g⟩ := (discharge_iff m.basis _ vs ws).mpr ⟨direct, rfl⟩
  obtain ⟨read, size⟩ := rebuild g p.reduction
  exact ⟨vs, jobs, ws, values, d, g, direct, read,
    child_fits profile (dims s (by simp) _ _ _ d) _ _ short size⟩

end RecursiveV3.Suffix
