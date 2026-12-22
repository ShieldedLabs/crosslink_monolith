module

public import Wiring
public import Mathlib.Logic.Equiv.Fin.Basic

@[expose] public section

/-!
The destination guard in `engine/src/flat/wiring.rs` has one 32-bit word per
row and a sticky overlap mask. `Fin n` and `Fin 32` encode the bounds required
for safe indexing and shifting. The batched guard for contiguous
writes agrees with expanding them into individual slots. Reads of a source are unrestricted.
-/
namespace FatPointer.WireGuard

abbrev Slot (n : ℕ) := Fin n × Fin 32

structure Destinations (n : ℕ) where
  seen : Fin n → BitVec 32
  overlap : BitVec 32

variable {n : ℕ}

def empty : Destinations n := ⟨fun _ => 0, 0⟩

def mask (j : Fin 32) : BitVec 32 := 1#32 <<< j.val

/-- Both updates use the old row word. -/
def mark (s : Destinations n) (p : Slot n) : Destinations n :=
  let bit := mask p.2
  ⟨fun i => if i = p.1 then s.seen i ||| bit else s.seen i,
   s.overlap ||| (s.seen p.1 &&& bit)⟩

def clear (s : Destinations n) (p : Slot n) : Prop :=
  (s.seen p.1).getLsbD p.2.val = false

theorem mask_bit (j : Fin 32) (i : ℕ) :
    (mask j).getLsbD i = decide (i = j.val) := by
  simp only [mask, BitVec.getLsbD_shiftLeft, BitVec.getLsbD_one]
  by_cases h : i = j.val
  · simp [h, j.isLt]
  · rcases lt_or_gt_of_ne h with lt | gt
    · simp [lt, h]
    · simp [h, show i - j.val ≠ 0 by omega]

theorem mask_zero (word : BitVec 32) (j : Fin 32) :
    word &&& mask j = 0#32 ↔ word.getLsbD j.val = false := by
  constructor
  · intro h
    have eq := congrArg (fun x : BitVec 32 => x.getLsbD j.val) h
    simp only [BitVec.getLsbD_and, mask_bit, BitVec.getLsbD_zero] at eq
    simpa using eq
  · intro h
    apply BitVec.eq_of_getLsbD_eq
    intro i _
    simp only [BitVec.getLsbD_and, mask_bit, BitVec.getLsbD_zero]
    by_cases he : i = j.val
    · rw [he, h]; simp
    · simp [he]

/-- Each repeated key, zero suffix, or copy uses at most eight consecutive
input columns. The batched guard uses the same bit convention as mark. -/
def spanMask (first count : ℕ) : BitVec 32 :=
  ((1#32 <<< count) - 1#32) <<< first

def markSpan (s : Destinations n) (row : Fin n) (first count : ℕ) : Destinations n :=
  let bits := spanMask first count
  ⟨fun i => if i = row then s.seen i ||| bits else s.seen i,
   s.overlap ||| (s.seen row &&& bits)⟩

private theorem spanMask_bit (first count j : ℕ) (hc : count ≤ 8) (hj : j < 32) :
    (spanMask first count).getLsbD j = decide (first ≤ j ∧ j < first + count) := by
  have low : ∀ k : Fin 9, ∀ i : Fin 32,
      ((1#32 <<< k.val) - 1#32).getLsbD i.val = decide (i.val < k.val) := by decide
  have h := low ⟨count, by omega⟩ ⟨j - first, by omega⟩
  simp only [spanMask, BitVec.getLsbD_shiftLeft, h, hj, decide_true, Bool.true_and]
  rw [Bool.eq_iff_iff]
  simp only [Bool.and_eq_true, decide_eq_true_eq]
  simp; omega

/-- Batching preserves both the row masks and the sticky collision flag
of a run of scalar writes, even when the guard already contains entries. -/
theorem markSpan_fold (s : Destinations n) (row : Fin n) (first count : ℕ)
    (hc : count ≤ 8) (bound : first + count ≤ 32) :
    markSpan s row first count =
      ((List.finRange count).map fun j => (row, (⟨first + j.val, by omega⟩ : Fin 32))).foldl mark s := by
  induction count with
  | zero => simp [markSpan, spanMask]
  | succ k ih =>
    rw [List.finRange_succ_last, List.map_append, List.foldl_append]
    simp only [List.map_map, Function.comp_def, Fin.val_castSucc, List.map_cons, List.map_nil,
      List.foldl_cons, List.foldl_nil, Fin.val_last, ← ih (by omega) (by omega)]
    simp only [markSpan, mark, Destinations.mk.injEq, ite_true]
    constructor
    · funext i
      by_cases hr : i = row
      · simp only [hr, ite_true]
        apply BitVec.eq_of_getLsbD_eq
        intro j hj
        rw [Bool.eq_iff_iff]
        simp only [BitVec.getLsbD_or, spanMask_bit _ _ _ hc hj, spanMask_bit first k _ (by omega) hj,
          mask_bit, Bool.or_eq_true, decide_eq_true_eq]
        cases (s.seen row).getLsbD j <;> simp; omega
      · simp [hr]
    · apply BitVec.eq_of_getLsbD_eq
      intro j hj
      rw [Bool.eq_iff_iff]
      simp only [BitVec.getLsbD_or, BitVec.getLsbD_and, spanMask_bit _ _ _ hc hj,
        spanMask_bit first k _ (by omega) hj, mask_bit, Bool.or_eq_true,
        Bool.and_eq_true, decide_eq_true_eq]
      cases s.overlap.getLsbD j <;> cases (s.seen row).getLsbD j <;> simp <;> omega

/-- Once set, the overlap flag can never clear. -/
theorem mark_zero (s : Destinations n) (p : Slot n) :
    (mark s p).overlap = 0#32 ↔ s.overlap = 0#32 ∧ clear s p := by
  simp only [mark, clear, BitVec.or_eq_zero_iff, mask_zero]

theorem clear_mark (s : Destinations n) (p q : Slot n) :
    clear (mark s p) q ↔ clear s q ∧ p ≠ q := by
  simp only [clear, mark, ne_eq, Prod.ext_iff]
  by_cases h : q.1 = p.1
  · simp only [h, ite_true, BitVec.getLsbD_or, mask_bit]
    simp [Fin.ext_iff, ← @eq_comm ℕ q.2.val p.2.val]
  · simp [h, Ne.symm h]

/-- The forward fold accounts for a possibly nonempty initial state.
In particular, it detects a collision either against the initial state
or between any two positions in the input list. -/
theorem fold_zero (s : Destinations n) (slots : List (Slot n)) :
    (slots.foldl mark s).overlap = 0#32 ↔
      s.overlap = 0#32 ∧ (∀ p ∈ slots, clear s p) ∧ slots.Pairwise (· ≠ ·) := by
  induction slots generalizing s with
  | nil => simp
  | cons p slots ih =>
    simp only [List.foldl_cons, ih, mark_zero, clear_mark, List.pairwise_cons,
      List.forall_mem_cons, forall_and]
    tauto

theorem guard_iff (slots : List (Slot n)) :
    (slots.foldl mark empty).overlap = 0#32 ↔ slots.Pairwise (· ≠ ·) := by
  rw [fold_zero]
  simp [empty, clear]

variable {F : Type}

/-- `Wire.col` ranges over all 18 columns, including the four outputs.
The row is signature-local in the Rust guard. -/
def slot (w : Wiring.Wire F n) : Slot n :=
  (w.row, ⟨w.col.val, Nat.lt_trans w.col.isLt (by decide : 18 < 32)⟩)

def accepts (xs : List (Wiring.Wire F n)) : Prop :=
  ((xs.map slot).foldl mark empty).overlap = 0#32

theorem accepts_iff_distinct (xs : List (Wiring.Wire F n)) :
    accepts xs ↔ Wiring.Distinct xs := by
  rw [accepts, guard_iff, List.pairwise_map, Wiring.Distinct]
  apply List.Pairwise.iff
  intro a b
  simp only [slot, ne_eq, Prod.ext_iff, Fin.ext_iff]
  tauto

variable {m : ℕ}

/-- Relocate both destinations and sources into signature `i`'s block of rows. -/
def atSignature (i : Fin m) : Wiring.Wire F n → Wiring.Wire F (m * n)
  | .fix r c v => .fix (finProdFinEquiv (i, r)) c v
  | .copy r c s k => .copy (finProdFinEquiv (i, r)) c (finProdFinEquiv (i, s)) k

theorem row_atSignature (i : Fin m) (w : Wiring.Wire F n) :
    (atSignature i w).row = finProdFinEquiv (i, w.row) := by
  cases w <;> rfl

theorem row_offset (i : Fin m) (w : Wiring.Wire F n) :
    (atSignature i w).row.val = i.val * n + w.row.val := by
  rw [row_atSignature, finProdFinEquiv_apply_val, Nat.mul_comm, Nat.add_comm]

theorem col_atSignature (i : Fin m) (w : Wiring.Wire F n) :
    (atSignature i w).col = w.col := by
  cases w <;> rfl

def batch (xs : Fin m → List (Wiring.Wire F n)) : List (Wiring.Wire F (m * n)) :=
  (List.finRange m).flatMap fun i => (xs i).map (atSignature i)

/-- The verifier initializes a fresh guard for each signature. Their row
blocks are disjoint, so accepting them all is equivalent to checking the
distinctness premise of `Wiring.batching_count` for the combined schedule. -/
theorem batch_distinct_iff (xs : Fin m → List (Wiring.Wire F n)) :
    Wiring.Distinct (batch xs) ↔ ∀ i, accepts (xs i) := by
  simp only [accepts_iff_distinct, Wiring.Distinct, batch, List.pairwise_flatMap,
    List.pairwise_map, row_atSignature, col_atSignature, ne_eq, Equiv.apply_eq_iff_eq,
    Prod.mk.injEq, true_and, List.mem_finRange, forall_true_left]
  refine ⟨And.left, fun h => ⟨h, ?_⟩⟩
  apply (List.nodup_iff_pairwise_ne.mp (List.nodup_finRange m)).imp
  intro i j hij x hx y hy
  obtain ⟨a, _, rfl⟩ := List.mem_map.mp hx
  obtain ⟨b, _, rfl⟩ := List.mem_map.mp hy
  left
  rw [row_atSignature, row_atSignature]
  exact fun e => hij (congrArg Prod.fst (finProdFinEquiv.injective e))

end FatPointer.WireGuard
