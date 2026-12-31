module
public import RustField.Unit
@[expose] public section
open ScalarBridge
namespace Compact.Ring

noncomputable def frob : Nat → E → E
  | 0, x => x
  | n+1, x => times (frob n x) (frob n x)

theorem times_add_left (a b c : E) :
    times (plus a b) c = plus (times a c) (times b c) := by
  rw [times_comm _ c, times_plus, times_comm c a, times_comm c b]

theorem plus_cancel (a b c : E) :
    plus (plus a b) (plus b c) = plus a c := by
  rw [plus_assoc, ← plus_assoc b b c, plus_self, plus_comm zero, plus_zero]

theorem square_plus (a b : E) :
    times (plus a b) (plus a b) = plus (times a a) (times b b) := by
  rw [times_plus, times_add_left, times_add_left, times_comm b a, plus_cancel]

theorem square_times (a b : E) :
    times (times a b) (times a b) = times (times a a) (times b b) := by
  rw [times_assoc, ← times_assoc b a, times_comm b a, times_assoc, ← times_assoc]

theorem frob_plus (n : Nat) (a b : E) :
    frob n (plus a b) = plus (frob n a) (frob n b) := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [frob, ih, square_plus]

theorem frob_times (n : Nat) (a b : E) :
    frob n (times a b) = times (frob n a) (frob n b) := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [frob, ih, square_times]

theorem frob_comp (m n : Nat) (a : E) :
    frob m (frob n a) = frob (n + m) a := by
  induction m with
  | zero => rfl
  | succ m ih =>
    change times (frob m (frob n a)) (frob m (frob n a)) =
      times (frob (n + m) a) (frob (n + m) a)
    rw [ih]

theorem frob_zero (n : Nat) : frob n zero = zero := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [frob, ih, times_zero]

theorem scalar_frob (n : Nat) (a : E) :
    scalar (frob n a) = FlatProtocol.Algebra.frob (scalar a) n := by
  induction n with
  | zero => rfl
  | succ n ih =>
    unfold FlatProtocol.Algebra.frob at *
    rw [List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil, frob, times_scalar, ih]

end Compact.Ring
