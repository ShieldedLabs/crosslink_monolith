module
public import RustSquare.Diagonal
@[expose] public section

namespace RustSquare
open Aeneas Aeneas.Std Result ScalarBridge
open FlatProtocol
noncomputable section

def fromE (x : E) : field.E := ⟨x.c0, x.c1, x.c2⟩
def toE (x : field.E) : E := ⟨x.c0, x.c1, x.c2⟩

theorem reduced_ok (p : U128) : field.reduce p = ok (RustField.reduced p) :=
  RustField.reduce_ok p

theorem limbs (x : E) :
    (⟨RustField.reduced (RustField.product x.c0 x.c0),
       RustField.reduced (RustField.product x.c2 x.c2),
       RustField.reduced (RustField.product x.c1 x.c1 ^^^ RustField.product x.c2 x.c2)⟩ : E)
       = times x x := by
  have hc := base_correct
  unfold BaseCorrect at hc
  apply extE <;>
    simp only [RustField.reduced_xor, val_xor, hc, times_c0, times_c1, times_c2,
      kmul_comm x.c2 x.c1, kmul_comm x.c1 x.c0, kmul_comm x.c2 x.c0]
  · rw [Nat.xor_assoc, Nat.xor_self, Nat.xor_zero]
  · simp
  · rw [Nat.xor_comm (Algebra.kmul x.c0.val x.c2.val) (Algebra.kmul x.c1.val x.c1.val),
      Nat.xor_assoc _ (Algebra.kmul x.c0.val x.c2.val) (Algebra.kmul x.c0.val x.c2.val), Nat.xor_self, Nat.xor_zero]

theorem square_ok (x : E) : square (fromE x) = ok (fromE (times x x)) := by
  rw [← limbs]
  simp only [square, field.E.square, fromE, spread_product, lift, bind_ok, reduced_ok, field.E.new]

theorem square_correct (x : field.E) :
    ∃ r, square x = ok r ∧ scalar (toE r) = Algebra.mul (scalar (toE x)) (scalar (toE x)) :=
  ⟨_, square_ok (toE x), times_scalar _ _⟩

/-- Repeated application of the extracted, fallible Rust body. -/
def repeatSquare (x : field.E) : Nat → Result field.E
  | 0 => ok x
  | n+1 => Aeneas.Std.bind (repeatSquare x n) square

def iter (x : E) : Nat → E
  | 0 => x
  | n+1 => times (iter x n) (iter x n)

theorem repeat_ok (x : E) (n : Nat) :
    repeatSquare (fromE x) n = ok (fromE (iter x n)) := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [repeatSquare, ih, iter, bind_ok]
    exact square_ok (iter x n)

theorem frob_succ (x n : Nat) :
    Algebra.frob x (n+1) = Algebra.mul (Algebra.frob x n) (Algebra.frob x n) := by
  simp only [Algebra.frob, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]

theorem iter_scalar (x : E) (n : Nat) : scalar (iter x n) = Algebra.frob (scalar x) n := by
  induction n with
  | zero => rfl
  | succ n ih => rw [iter, times_scalar, ih, frob_succ]

theorem repeat_correct (x : field.E) (n : Nat) :
    ∃ r, repeatSquare x n = ok r ∧ scalar (toE r) = Algebra.frob (scalar (toE x)) n :=
  ⟨_, repeat_ok (toE x) n, iter_scalar _ _⟩

theorem iter_add (x y : E) (n : Nat) :
    iter (plus x y) n = plus (iter x n) (iter y n) := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [iter, ih, iter, iter, times_plus, times_comm, times_plus,
      times_comm (plus _ _), times_plus, times_comm (iter y n) (iter x n),
      plus_assoc, ← plus_assoc (times (iter x n) (iter y n)), plus_self,
      plus_comm zero, plus_zero]

theorem iter_mul (x y : E) (n : Nat) :
    iter (times x y) n = times (iter x n) (iter y n) := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [iter, ih, iter, iter, times_assoc, ← times_assoc (iter y n),
      times_comm (iter y n) (iter x n), times_assoc, times_assoc]

theorem frob_add (x y n : Nat) (hx : x < 2^192) (hy : y < 2^192) :
    Algebra.frob (x ^^^ y) n = (Algebra.frob x n ^^^ Algebra.frob y n) := by
  have h := congrArg scalar (iter_add (ofScalar x) (ofScalar y) n)
  simpa only [iter_scalar, plus_eq, scalar_ofScalar _ hx, scalar_ofScalar _ hy] using h

theorem frob_mul (x y n : Nat) (hx : x < 2^192) (hy : y < 2^192) :
    Algebra.frob (Algebra.mul x y) n = Algebra.mul (Algebra.frob x n) (Algebra.frob y n) := by
  have h := congrArg scalar (iter_mul (ofScalar x) (ofScalar y) n)
  simpa only [iter_scalar, times_scalar, scalar_ofScalar _ hx, scalar_ofScalar _ hy] using h

theorem frob_lt (x n : Nat) (hx : x < 2^192) : Algebra.frob x n < 2^192 := by
  simpa only [iter_scalar, scalar_ofScalar _ hx] using scalar_lt (iter (ofScalar x) n)

end
end RustSquare
