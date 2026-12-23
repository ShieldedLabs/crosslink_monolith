module
public import RustActive.Prefix

/-! An in-place fold of each adjacent pair contracts the lowest
    remaining index bit, exactly as in the independent MLE. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open ScalarBridge FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1000000
noncomputable section

def blend (t a b : E) := plus a (times t (plus a b))

def adjacent (t : E) : List E → List E
  | a::b::xs => blend t a b :: adjacent t xs
  | _ => []

def evaluateFrom (p : List E) (i : Nat) : List E → E
  | [] => zero
  | x :: xs => plus (times x (weight p i)) (evaluateFrom p (i+1) xs)

private theorem sum_from (xs : Point) (a : Scalar) :
    xs.foldl (· ^^^ ·) a = (a ^^^ Algebra.sum xs) := by
  induction xs generalizing a with
  | nil => simp [Algebra.sum]
  | cons x xs ih =>
    unfold Algebra.sum
    rw [List.foldl_cons,List.foldl_cons,ih,ih (0 ^^^ x)]
    simp only [Nat.zero_xor,Nat.xor_assoc]

theorem evaluate_spec (p xs : List E) (i : Nat) :
    scalar (evaluateFrom p i xs) = Algebra.sum (((xs.map scalar).zipIdx i).map
      (fun entry => Algebra.mul entry.1 (Algebra.atIndex (p.map scalar) entry.2))) := by
  induction xs generalizing i with
  | nil => rw [evaluateFrom,zero_scalar,List.map_nil,List.zipIdx_nil,List.map_nil]; rfl
  | cons x xs ih =>
    simp only [evaluateFrom,plus_eq,times_scalar,weight_eq,ih,List.map_cons,List.zipIdx_cons]
    unfold Algebra.sum
    rw [List.foldl_cons,Nat.zero_xor,sum_from _ (Algebra.mul _ _)]
    rfl

theorem mle_spec (xs p : List E) :
    scalar (evaluateFrom p 0 xs) = Algebra.mle (xs.map scalar) (p.map scalar) :=
  evaluate_spec p xs 0

private theorem blend_correct (a b t w : E) :
    times (blend t a b) w =
      plus (times a (times (plus one t) w)) (times b (times t w)) := by
  rw [←times_assoc,←times_assoc,←times_left,blend,times_plus,times_plus,times_one,
    times_comm t a,times_comm t b,plus_assoc]

theorem contract (t : E) (p : List E) (i n : Nat) (xs : List E) (len : xs.length = 2*n) :
    evaluateFrom p i (adjacent t xs) = evaluateFrom (t :: p) (2*i) xs := by
  induction n generalizing i xs with
  | zero =>
    have eq := List.eq_nil_of_length_eq_zero (show xs.length = 0 by omega)
    subst xs
    rfl
  | succ n ih =>
    rcases xs with _ | ⟨a, _ | ⟨b,xs⟩⟩
    · simp at len
    · simp at len
    rw [List.length_cons,List.length_cons] at len
    simp only [adjacent,evaluateFrom,even_weight,odd_weight,blend_correct,plus_assoc]
    rw [ih (i+1) xs (by omega),show 2*(i+1) = 2*i+1+1 by omega]

theorem adjacent_size (t : E) (n : Nat) (xs : List E) (len : xs.length = 2*n) :
    (adjacent t xs).length = n := by
  induction n generalizing xs with
  | zero =>
    have eq := List.eq_nil_of_length_eq_zero (show xs.length = 0 by omega)
    subst xs
    rfl
  | succ n ih =>
    rcases xs with _ | ⟨a, _ | ⟨b,xs⟩⟩
    · simp at len
    · simp at len
    rw [List.length_cons,List.length_cons] at len
    rw [adjacent,List.length_cons,ih xs (by omega)]

end
end Compact.Portable.WhirFold
