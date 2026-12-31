module
public import FlatProtocol
@[expose] public section
namespace ScalarBridge
open FlatProtocol.Algebra

def timesX (x : ℕ) : ℕ := (x <<< 1) % 2^64 ^^^ (if x.testBit 63 then 27 else 0)

theorem timesX_xor (x y : ℕ) : timesX (x ^^^ y) = (timesX x ^^^ timesX y) := by
  have low : ((x ^^^ y) <<< 1) % 2^64 = ((x <<< 1) % 2^64 ^^^ (y <<< 1) % 2^64) := by
    apply Nat.eq_of_testBit_eq
    intro i
    simp only [Nat.shiftLeft_xor_distrib, Nat.testBit_mod_two_pow, Nat.testBit_xor]
    cases decide (i < 64) <;> simp
  unfold timesX
  rw [low, Nat.testBit_xor]
  cases x.testBit 63 <;> cases y.testBit 63 <;> simp
  · ac_rfl
  · ac_rfl
  · rw [show ∀ a b : ℕ, (a ^^^ 27 ^^^ (b ^^^ 27)) = a ^^^ b from by
          intro a b
          calc
            _ = (a ^^^ b) ^^^ (27 ^^^ 27) := by ac_rfl
            _ = _ := by simp]

def runK (b : ℕ) (is : List ℕ) (x z : ℕ) : ℕ :=
  (is.foldl (fun (p : ℕ × ℕ) i =>
    (timesX p.1, if b.testBit i then p.2 ^^^ p.1 else p.2)) (x,z)).2

theorem runK_cons (b i : ℕ) (is : List ℕ) (x z : ℕ) :
    runK b (i::is) x z = runK b is (timesX x) (if b.testBit i then z ^^^ x else z) := rfl

theorem runK_left (b : ℕ) (is : List ℕ) (x y z w : ℕ) :
    runK b is (x ^^^ y) (z ^^^ w) = (runK b is x z ^^^ runK b is y w) := by
  induction is generalizing x y z w with
  | nil => rfl
  | cons i is ih =>
    rw [runK_cons, runK_cons, runK_cons, timesX_xor, ← ih]
    cases b.testBit i <;> simp
    ac_rfl

theorem runK_right (b c : ℕ) (is : List ℕ) (x z w : ℕ) :
    runK (b ^^^ c) is x (z ^^^ w) = (runK b is x z ^^^ runK c is x w) := by
  induction is generalizing x z w with
  | nil => rfl
  | cons i is ih =>
    rw [runK_cons, runK_cons, runK_cons, Nat.testBit_xor, ← ih]
    cases b.testBit i <;> cases c.testBit i <;> simp
    · ac_rfl
    · ac_rfl
    · rw [show (z ^^^ x ^^^ (w ^^^ x)) = (z ^^^ w) from by
            calc
              _ = (z ^^^ w) ^^^ (x ^^^ x) := by ac_rfl
              _ = _ := by simp]

theorem kmul_left (x y z : ℕ) :
    kmul (x ^^^ y) z = (kmul x z ^^^ kmul y z) := by
  simpa only [Nat.xor_self, kmul, runK, timesX] using runK_left z (List.range 64) x y 0 0

theorem kmul_right (x y z : ℕ) :
    kmul x (y ^^^ z) = (kmul x y ^^^ kmul x z) := by
  simpa only [Nat.xor_self, kmul, runK, timesX] using runK_right y z (List.range 64) x 0 0
end ScalarBridge
