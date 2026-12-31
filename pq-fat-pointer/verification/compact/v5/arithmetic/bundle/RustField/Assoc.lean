module
public import RustField.Equations
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std FlatProtocol.Algebra RustField

/-- Every linear function commuting with multiplication by X passes
through every iteration of the base-field multiplication loop. -/
theorem runK_map (b : Nat) (f : Nat → Nat)
    (fxor : ∀ x y, f (x ^^^ y) = (f x ^^^ f y))
    (fx : ∀ x, f (timesX x) = timesX (f x))
    (is : List Nat) (x z : Nat) :
    f (runK b is x z) = runK b is (f x) (f z) := by
  induction is generalizing x z with
  | nil => rfl
  | cons i is ih =>
    rw [runK_cons, runK_cons, ih, fx]
    cases b.testBit i <;> simp [fxor]

theorem kmul_map (b : Nat) (f : Nat → Nat)
    (fxor : ∀ x y, f (x ^^^ y) = (f x ^^^ f y))
    (fx : ∀ x, f (timesX x) = timesX (f x))
    (x : Nat) :
    f (kmul x b) = kmul (f x) b := by
  have zero : f 0 = 0 := by simpa only [Nat.xor_self] using fxor 0 0
  have h := runK_map b f fxor fx (List.range 64) x 0
  rw [zero] at h
  exact h

theorem timesX_kmul (x b : Nat) : timesX (kmul x b) = kmul (timesX x) b :=
  kmul_map b timesX timesX_xor (fun _ => rfl) x

theorem kmul_swap (x b c : Nat) : kmul (kmul x b) c = kmul (kmul x c) b :=
  kmul_map b (fun y => kmul y c) (fun a b => kmul_left a b c)
    (fun y => (timesX_kmul y c).symm) x

theorem kmul_comm (x y : U64) : kmul x.val y.val = kmul y.val x.val := by
  rw [← base_correct, ← base_correct, product_comm]

theorem kmul_assoc (a b c : U64) :
    kmul (kmul a.val b.val) c.val = kmul a.val (kmul b.val c.val) := by
  rw [kmul_comm a b, kmul_swap, ← base_correct b c, kmul_comm]

theorem times_c0 (a b : E) :
    (times a b).c0.val = (kmul a.c0.val b.c0.val ^^^ kmul a.c1.val b.c2.val ^^^ kmul a.c2.val b.c1.val) := by
  have h := base_correct
  unfold BaseCorrect at h
  simp only [times, reduced_xor, val_xor, h, cross]
  ac_rfl

theorem times_c1 (a b : E) :
    (times a b).c1.val = (kmul a.c0.val b.c1.val ^^^ kmul a.c1.val b.c0.val ^^^
      kmul a.c1.val b.c2.val ^^^ kmul a.c2.val b.c1.val ^^^ kmul a.c2.val b.c2.val) := by
  have h := base_correct
  unfold BaseCorrect at h
  simp only [times, reduced_xor, val_xor, h, cross]
  ac_rfl

theorem times_c2 (a b : E) :
    (times a b).c2.val = (kmul a.c0.val b.c2.val ^^^ kmul a.c1.val b.c1.val ^^^
      kmul a.c2.val b.c0.val ^^^ kmul a.c2.val b.c2.val) := by
  have h := base_correct
  unfold BaseCorrect at h
  simp only [times, reduced_xor, val_xor, h, cross]
  ac_rfl

theorem extE (a b : E) (h0 : a.c0.val = b.c0.val) (h1 : a.c1.val = b.c1.val)
    (h2 : a.c2.val = b.c2.val) : a = b := by
  cases a
  cases b
  exact field.E.mk.injEq .. |>.mpr ⟨UScalar.eq_of_val_eq h0, UScalar.eq_of_val_eq h1, UScalar.eq_of_val_eq h2⟩

theorem times_plus (a b c : E) : times a (plus b c) = plus (times a b) (times a c) := by
  apply extE <;> simp only [times_c0, times_c1, times_c2, plus, val_xor, kmul_right] <;> ac_rfl

set_option maxHeartbeats 1500000 in
theorem times_assoc (a b c : E) : times (times a b) c = times a (times b c) := by
  apply extE <;> simp only [times_c0, times_c1, times_c2, kmul_left, kmul_right, kmul_assoc] <;> ac_rfl
end ScalarBridge
