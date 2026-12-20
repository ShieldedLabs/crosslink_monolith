module

public import Pilot.Read

/-!
# Roster rows

Compare all 48 bytes of each key with every preceding key. Neither the
well-formedness of stakes nor key uniqueness depends on signer selection.
The postconditions cover early returns and the successful full scans.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP Pilot
namespace RustPilot
set_option maxHeartbeats 1000000

private theorem same_key_loop_spec (p : Slice U8) (i j k : Usize)
    (hi : i.val < 1024) (hj : j.val < i.val) (hp : 52 * i.val + 52 ≤ p.val.length) :
    RustRoster.same_key_loop p i j k ⦃ b => (b = true ↔ ∀ r, k.val ≤ r → r < 48 →
        byte (bytes p) (52 * i.val + r) = byte (bytes p) (52 * j.val + r)) ⦄ := by
  unfold RustRoster.same_key_loop
  split
  · have hk : k.val < 48 := by scalar_tac
    step as ⟨x, hx⟩
    step as ⟨u, hu⟩
    step as ⟨a, ha⟩
    step as ⟨y, hy⟩
    step as ⟨v, hv⟩
    step as ⟨b, hb⟩
    have eq : a = b ↔
        byte (bytes p) (52 * i.val + k.val) = byte (bytes p) (52 * j.val + k.val) := by
      rw [byte_eq _ _ (by omega), byte_eq _ _ (by omega)]
      constructor
      · intro e
        simp [ha, hb, hu, hv, hx, hy] at e
        exact congrArg UScalar.val e
      · intro e
        apply UScalar.eq_of_val_eq
        simpa [ha, hb, hu, hv, hx, hy] using e
    split
    · rename_i ne
      simp only [spec_ok, Bool.false_eq_true, false_iff]
      exact fun h => (bne_iff_ne.mp ne) (eq.mpr (h k.val le_rfl hk))
    · rename_i same
      have e := eq.mp (UScalar.eq_of_val_eq (by simpa using same))
      step as ⟨next, hnext⟩
      apply spec_mono (same_key_loop_spec p i j next hi hj hp)
      intro ok ih
      rw [ih]
      constructor
      · intro h r hr hr'
        by_cases he : r = k.val
        · exact he.symm ▸ e
        · exact h r (by omega) hr'
      · exact fun h r hr => h r (by omega)
  · have hk : 48 ≤ k.val := by scalar_tac
    simp only [spec_ok, true_iff]
    intro r hr hr'
    omega
termination_by 48 - k.val
decreasing_by scalar_decr_tac

theorem same_key_spec (p : Slice U8) (i j : Usize)
    (hi : i.val < 1024) (hj : j.val < i.val) (hp : 52 * i.val + 52 ≤ p.val.length) :
    RustRoster.same_key p i j ⦃ b => (b = true ↔ sameKey (bytes p) i.val j.val) ⦄ := by
  apply spec_mono (same_key_loop_spec p i j 0#usize hi hj hp)
  intro b h
  simpa [sameKey] using h

private theorem fresh_key_loop_spec (p : Slice U8) (i j : Usize)
    (hi : i.val < 1024) (hp : 52 * i.val + 52 ≤ p.val.length) :
    RustRoster.fresh_key_loop p i j ⦃ b => (b = true ↔
      ∀ r, j.val ≤ r → r < i.val → ¬ sameKey (bytes p) i.val r) ⦄ := by
  unfold RustRoster.fresh_key_loop
  split
  · have hj : j.val < i.val := by scalar_tac
    apply spec_bind (same_key_spec p i j hi hj hp)
    intro same eq
    split
    · rename_i dupe
      simp only [spec_ok, Bool.false_eq_true, false_iff]
      exact fun h => h j.val le_rfl hj (eq.mp dupe)
    · rename_i fresh
      have hne := mt eq.mpr fresh
      step as ⟨next, hnext⟩
      apply spec_mono (fresh_key_loop_spec p i next hi hp)
      intro ok ih
      rw [ih]
      constructor
      · intro h r hr hr'
        by_cases he : r = j.val
        · exact he.symm ▸ hne
        · exact h r (by omega) hr'
      · exact fun h r hr => h r (by omega)
  · have hj : i.val ≤ j.val := by scalar_tac
    simp only [spec_ok, true_iff]
    intro r hr hr'
    omega
termination_by i.val - j.val
decreasing_by scalar_decr_tac

theorem fresh_key_spec (p : Slice U8) (i : Usize)
    (hi : i.val < 1024) (hp : 52 * i.val + 52 ≤ p.val.length) :
    RustRoster.fresh_key p i ⦃ b => (b = true ↔
        ∀ j < i.val, ¬ sameKey (bytes p) i.val j) ⦄ := by
  apply spec_mono (fresh_key_loop_spec p i 0#usize hi hp)
  intro b h
  simpa using h

private theorem valid_rows_loop_spec (p : Slice U8) (n i : Usize)
    (hn : n.val ≤ 1024) (hp : 52 * n.val ≤ p.val.length) :
    RustRoster.valid_rows_loop p n i ⦃ b => (b = true ↔
      ∀ r, i.val ≤ r → r < n.val → stake (bytes p) r ≠ 0 ∧
        ∀ j < r, ¬ sameKey (bytes p) r j) ⦄ := by
  unfold RustRoster.valid_rows_loop
  split
  · have hi : i.val < n.val := by scalar_tac
    apply spec_bind (stake_spec p i (by omega) (by omega))
    intro weight hw
    split
    · rename_i zero
      simp only [spec_ok, Bool.false_eq_true, false_iff]
      intro h
      exact (h i.val le_rfl hi).1 (by rw [← hw, zero]; rfl)
    · rename_i pos
      have nz : stake (bytes p) i.val ≠ 0 :=
        fun h => pos (UScalar.eq_of_val_eq (hw.trans h))
      apply spec_bind (fresh_key_spec p i (by omega) (by omega))
      intro fresh hf
      split
      · rename_i hfresh
        step as ⟨next, hnext⟩
        apply spec_mono (valid_rows_loop_spec p n next hn hp)
        intro ok ih
        rw [ih]
        constructor
        · intro h r hr hr'
          by_cases he : r = i.val
          · subst r
            exact ⟨nz, hf.mp hfresh⟩
          · exact h r (by omega) hr'
        · exact fun h r hr => h r (by omega)
      · rename_i dupe
        simp only [spec_ok, Bool.false_eq_true, false_iff]
        exact fun h => dupe (hf.mpr (h i.val le_rfl hi).2)
  · have hi : n.val ≤ i.val := by scalar_tac
    simp only [spec_ok, true_iff]
    intro r hr hr'
    omega
termination_by n.val - i.val
decreasing_by scalar_decr_tac

/-- The two row checks are equivalent to positive stake and pairwise
    distinct public keys across the whole roster, including non-signers. -/
theorem valid_rows_spec (p : Slice U8) (n : Usize)
    (hn : n.val ≤ 1024) (hp : 52 * n.val ≤ p.val.length) :
    RustRoster.valid_rows p n ⦃ b => (b = true ↔
       ((∀ i < n.val, stake (bytes p) i ≠ 0) ∧
        ∀ i < n.val, ∀ j < i, ¬ sameKey (bytes p) i j)) ⦄ := by
  apply spec_mono (valid_rows_loop_spec p n 0#usize hn hp)
  intro b h
  rw [h]
  constructor
  · intro valid
    exact ⟨fun i hi => (valid i (Nat.zero_le i) hi).1,
          fun i hi => (valid i (Nat.zero_le i) hi).2⟩
  · exact fun h i _ hi => ⟨h.1 i hi, h.2 i hi⟩

end RustPilot
