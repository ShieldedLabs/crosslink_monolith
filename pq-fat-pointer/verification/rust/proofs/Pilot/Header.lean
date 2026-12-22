module
public import Pilot.Read
@[expose] public section

open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP Pilot

namespace RustPilot

theorem nonzero_height_loop_spec (s : Slice U8) (j : Usize) (hs : s.val.length = 238) :
    RustRoster.nonzero_height_loop s j ⦃ b =>
      b = true ↔ ∃ k, j.val ≤ k ∧ k < 8 ∧ byte (bytes s) (64 + k) ≠ 0 ⦄ := by
  unfold RustRoster.nonzero_height_loop
  split
  · rename_i hj
    have hj' : j.val < 8 := by scalar_tac
    step as ⟨i, hi⟩
    step as ⟨x, hx⟩
    have key : byte (bytes s) (64 + j.val) = x.val := by
      rw [← hi, byte_eq s i.val (by omega), hx]
    split
    · rename_i hn
      rw [spec_ok]
      exact iff_of_true rfl ⟨j.val, le_rfl, hj', by rw [key]; scalar_tac⟩
    · rename_i hz
      step as ⟨next, hn⟩
      apply spec_mono (nonzero_height_loop_spec s next hs)
      intro b hb
      rw [hb]
      constructor
      · rintro ⟨k, hk, hko, h⟩
        exact ⟨k, by omega, hko, h⟩
      · rintro ⟨k, hk, hko, h⟩
        have hk' : k ≠ j.val := by
          rintro rfl
          rw [key] at h
          scalar_tac
        exact ⟨k, by omega, hko, h⟩
  · rename_i hj
    have : 8 ≤ j.val := by scalar_tac
    simp only [spec_ok, Bool.false_eq_true, false_iff]
    rintro ⟨k, hk, hko, _⟩
    omega
termination_by 8 - j.val
decreasing_by scalar_decr_tac

theorem nonzero_height_spec (s : Slice U8) (hs : s.val.length = 238) :
    RustRoster.nonzero_height s ⦃ b => b = true ↔ ∃ k < 8, byte (bytes s) (64 + k) ≠ 0 ⦄ := by
  simpa [RustRoster.nonzero_height] using nonzero_height_loop_spec s 0#usize hs

theorem clean_tail_spec (s : Slice U8) (i : Usize) (hs : s.val.length = 238) :
    RustRoster.clean_tail_loop s i ⦃ b =>
      b = true ↔ ∀ k, i.val ≤ k → k < 1024 → ¬ selected (bytes s) k ⦄ := by
  unfold RustRoster.clean_tail_loop
  split
  · rename_i hi
    have hi' : i.val < 1024 := by scalar_tac
    apply spec_bind (selected_spec s i hs hi')
    intro sel hsel
    split
    · rename_i h
      simp only [spec_ok, Bool.false_eq_true, false_iff]
      exact fun hno => hno _ le_rfl hi' (hsel.mp h)
    · rename_i h
      step as ⟨next, hn⟩
      apply spec_mono (clean_tail_spec s next hs)
      intro b hb
      rw [hb]
      constructor
      · intro rest k hk hk'
        by_cases he : k = i.val
        · subst k
          exact mt hsel.mpr h
        exact rest k (by omega) hk'
      · intro all k hk hk'
        exact all k (by omega) hk'
  · rename_i hi
    have : 1024 ≤ i.val := by scalar_tac
    rw [spec_ok]
    exact iff_of_true rfl (fun k hk hk' => by omega)
termination_by 1024 - i.val
decreasing_by scalar_decr_tac

end RustPilot
