module

public import FatPointer

@[expose] public section

/-!
A logical tree expands a batch into its individual seats and a multi-child merge
into its pairwise reductions. All leaves refer to one authenticated roster,
vote and bitmap. The validity bit is the result of the signature verifier.
This model assumes those bindings and the authenticity of the child proofs.
-/
namespace FatPointer

structure Roster where
  seats : ℕ
  stake : ℕ → ℕ
  selected : ℕ → Bool
  valid : ℕ → Bool

def Roster.amount (r : Roster) (i : ℕ) : ℕ :=
  if i < r.seats then r.stake i else 0

def Roster.counted (r : Roster) (i : ℕ) : ℕ :=
  if r.selected i then r.amount i else 0

/-- The last three arguments record the ordered seat indices, counted stake
and total stake. The indices are proof bookkeeping, absent from the journal. -/
inductive Fold (r : Roster) : ℕ → ℕ → List ℕ → ℕ → ℕ → Prop where
  | active {i weight : ℕ} (member : i < r.seats)
      (checked : seatWeight (r.stake i) (r.selected i) (r.valid i) = some weight) :
      Fold r i 1 [i] weight (r.stake i)
  | padding {i : ℕ} (outside : r.seats ≤ i) (clear : r.selected i = false) :
      Fold r i 1 [i] 0 0
  | merge {l k w s t s' t' : ℕ} {xs ys : List ℕ}
      (aligned : siblings l k w)
      (left : Fold r l w xs s t) (right : Fold r k w ys s' t') :
      Fold r l (2 * w) (xs ++ ys) (s + s') (t + t')

variable {r : Roster} {start width signed total : ℕ} {indices : List ℕ}

/-- Every intermediate result satisfies the bounds needed by the next merge
or the quorum comparator, assuming the host's unsigned 32-bit stake format. -/
theorem Fold.bounds (h : Fold r start width indices signed total)
    (bound : ∀ i < r.seats, r.stake i ≤ maxStake) :
    signed ≤ total ∧ total ≤ width * maxStake ∧ width ≤ 1024 := by
  induction h with
  | @active i weight member checked =>
    refine ⟨?_, by simpa using bound i member, by decide⟩
    simp only [seatWeight] at checked
    split at checked
    · contradiction
    · simp only [Option.some.injEq] at checked
      rw [← checked]
      split <;> simp
  | padding => simp
  | merge aligned _ _ ih₁ ih₂ =>
    simp only [siblings, decide_eq_true_eq] at aligned
    obtain ⟨hs, ht, _⟩ := merge_bounds aligned.2.1 ⟨ih₁.1, ih₁.2.1⟩ ⟨ih₂.1, ih₂.2.1⟩
    exact ⟨hs, ht, by omega⟩

theorem Fold.exact (h : Fold r start width indices signed total) :
    indices = List.range' start width ∧
    signed = (indices.map r.counted).sum ∧ total = (indices.map r.amount).sum ∧
    ∀ i ∈ indices, r.selected i = true →
      i < r.seats ∧ 0 < r.stake i ∧ r.valid i = true := by
  induction h with
  | @active i weight member checked =>
    simp only [seatWeight] at checked
    split at checked
    · contradiction
    · rename_i good
      simp only [Option.some.injEq] at checked
      refine ⟨by simp, by simp [Roster.counted, Roster.amount, member, checked],
              by simp [Roster.amount, member], ?_⟩
      simp only [List.mem_singleton]
      intro j hj selected
      subst j
      have pos : r.stake i ≠ 0 := fun hz => good (Or.inl hz)
      refine ⟨member, Nat.pos_of_ne_zero pos, ?_⟩
      cases hv : r.valid i with
      | false => exact False.elim (good (Or.inr ⟨selected, hv⟩))
      | true => rfl
  | padding outside clear =>
    simp [Roster.amount, Roster.counted, Nat.not_lt_of_ge outside, clear]
  | merge aligned _ _ ih₁ ih₂ =>
    obtain ⟨x, s, t, vx⟩ := ih₁
    obtain ⟨y, s', t', vy⟩ := ih₂
    simp only [siblings, decide_eq_true_eq] at aligned
    refine ⟨?_, by rw [List.map_append, List.sum_append, s, s'],
            by rw [List.map_append, List.sum_append, t, t'], ?_⟩
    · obtain ⟨_, _, _, _, adjacent, _⟩ := aligned
      rw [x, y, adjacent, List.range'_append_1, two_mul]
    · intro i hi
      exact (List.mem_append.mp hi).elim (vx i) (vy i)

/-- At a quorum root covering the roster, each index occurs exactly once.
Padding contributes no stake, and every counted seat has a valid signature. -/
theorem certificate (h : Fold r 0 width indices signed total)
    (cover : r.seats ≤ width) (q : quorum signed total) :
    indices.Nodup ∧ (∀ i < r.seats, i ∈ indices) ∧
    (∀ i < r.seats, r.selected i = true → 0 < r.stake i ∧ r.valid i = true) ∧
    2 * (indices.map r.amount).sum / 3 + 1 ≤ (indices.map r.counted).sum := by
  obtain ⟨order, s, t, valid⟩ := h.exact
  rw [← List.range_eq_range'] at order
  have all : ∀ i < r.seats, i ∈ indices := by
    intro i hi
    rw [order, List.mem_range]
    omega
  exact ⟨order.symm ▸ List.nodup_range, all, fun i hi sel => (valid i (all i hi) sel).2,
    by rw [← s, ← t]; exact (quorum_iff.mp q).2⟩

end FatPointer
