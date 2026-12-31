module
public import Ring.Funs
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

private theorem remaining (x : Usize) (nz : x ≠ 0#usize) : (1#usize).val ≤ x.val := by
  have z : x.val ≠ 0 := by
    intro h
    exact nz (UScalar.eq_of_val_eq h)
  scalar_tac

theorem frob_loop (x : E) (rounds : Usize) :
    spec (frobenius_8_loop x rounds) fun r => r = frob rounds.val x := by
  generalize hn : rounds.val = n
  induction n generalizing x rounds with
  | zero =>
    have zeroRounds : rounds = 0#usize := UScalar.eq_of_val_eq hn
    subst rounds
    rw [frobenius_8_loop.eq_def]
    simp [spec_ok, frob]
  | succ n ih =>
    have nz : rounds ≠ 0#usize := by
      intro h
      rw [h] at hn
      contradiction
    have test : (rounds != 0#usize) = true := by simp [nz]
    rw [frobenius_8_loop.eq_def]
    simp only [test, ite_true, square_model, bind_ok]
    apply spec_bind (Usize.sub_spec (remaining rounds nz))
    intro k hk
    have count : k.val = n := by scalar_tac
    apply spec_mono (ih _ k count)
    intro y hy
    have h := frob_comp n 1 x
    change frob n (times x x) = frob (1 + n) x at h
    rw [hy, Nat.add_comm n 1]
    exact h

theorem frob8 (x : E) (p : Usize) (bound : 8 * p.val ≤ Usize.max) :
    spec (frobenius_8 x p) fun r => r = frob (8 * p.val) x := by
  unfold frobenius_8 RING_MAP_WIDTH
  apply spec_bind (Usize.mul_spec (x := 8#usize) (y := p) bound)
  intro n hn
  exact spec_mono (frob_loop x n) (by simp [hn])

end
end RustRing
