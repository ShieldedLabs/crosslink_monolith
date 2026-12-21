module
public import Pilot.Read
@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP Pilot

namespace RustPilot

theorem totals_succ (s p : List UInt8) (n : Nat) :
    total p (n + 1) = total p n + stake p n ∧
    signed s p (n + 1) = signed s p n + (if selected s n then stake p n else 0) ∧
    count s (n + 1) = count s n + (if selected s n then 1 else 0) := by
  simp only [signed, total, count, Finset.sum_range_succ, and_self]

/-- Bounds remain valid even for unselected positions and maximum stakes. -/
theorem totals_bound (s p : List UInt8) (n : Nat) :
    signed s p n ≤ total p n ∧ total p n ≤ n * 4294967295 ∧ count s n ≤ n := by
  induction n with
  | zero => simp [signed, total, count]
  | succ n ih =>
    obtain ⟨ht, hs, hc⟩ := totals_succ s p n
    have := stake_lt p n
    rw [ht, hs, hc]
    split <;> omega

set_option maxHeartbeats 1000000 in
theorem tally_loop_spec (s p : Slice U8) (n : Usize)
    (hs : s.val.length = 238) (hn : n.val ≤ 1024) (hp : 52 * n.val ≤ p.val.length)
    (t a : U64) (c i : Usize) (hi : i.val ≤ n.val)
    (ht : t.val = total (bytes p) i.val)
    (ha : a.val = signed (bytes s) (bytes p) i.val)
    (hc : c.val = count (bytes s) i.val) :
    RustRoster.tally_loop s p n t a c i ⦃ x y z =>
      x.val = total (bytes p) n.val ∧
      y.val = signed (bytes s) (bytes p) n.val ∧
      z.val = count (bytes s) n.val ⦄ := by
  unfold RustRoster.tally_loop
  split
  · rename_i hlt
    have hlt' : i.val < n.val := by scalar_tac
    obtain ⟨hts, has, hcs⟩ := totals_succ (bytes s) (bytes p) i.val
    obtain ⟨bound1, bound2, bound3⟩ := totals_bound (bytes s) (bytes p) i.val
    have hweight := stake_lt (bytes p) i.val
    apply spec_bind (stake_spec p i (by omega) (by omega))
    intro w hw
    step as ⟨t', ht'⟩
    apply spec_bind (selected_spec s i hs (by omega))
    intro b hb
    split
    · rename_i h
      have hsel := hb.mp h
      step as ⟨a', ha'⟩
      step as ⟨c', hc'⟩
      step as ⟨i', hi'⟩
      exact tally_loop_spec s p n hs hn hp t' a' c' i' (by omega)
        (by rw [hi', hts, ht', ht, hw])
        (by rw [hi', has, ite_eq_left hsel, ha', ha, hw])
        (by rw [hi', hcs, ite_eq_left hsel, hc', hc])
    · rename_i h
      have hun := mt hb.mpr h
      step as ⟨i', hi'⟩
      exact tally_loop_spec s p n hs hn hp t' a c i' (by omega)
        (by rw [hi', hts, ht', ht, hw])
        (by rw [hi', has, ite_eq_right hun, Nat.add_zero, ha])
        (by rw [hi', hcs, ite_eq_right hun, Nat.add_zero, hc])
  · have eq : i.val = n.val := by scalar_tac
    rw [eq] at ht ha hc
    simpa using And.intro ht (And.intro ha hc)
termination_by n.val - i.val
decreasing_by all_goals scalar_decr_tac

theorem tally_spec (s p : Slice U8) (n : Usize)
    (hs : s.val.length = 238) (hn : n.val ≤ 1024) (hp : 52 * n.val ≤ p.val.length) :
    RustRoster.tally s p n ⦃ x y z =>
      x.val = total (bytes p) n.val ∧
      y.val = signed (bytes s) (bytes p) n.val ∧
      z.val = count (bytes s) n.val ⦄ := by
  exact tally_loop_spec s p n hs hn hp 0#u64 0#u64 0#usize 0#usize
    (by simp) (by simp [total]) (by simp [signed]) (by simp [count])

end RustPilot
