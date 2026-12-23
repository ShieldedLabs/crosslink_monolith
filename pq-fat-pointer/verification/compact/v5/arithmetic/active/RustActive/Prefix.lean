module
public import RustField.EqTable
@[expose] public section
namespace ScalarBridge
open FlatProtocol

noncomputable section
def weight (xs : List E) (n : Nat) := eqWords xs (bitsWords xs.length n)

theorem weight_eq (xs : List E) (n : Nat) :
    scalar (weight xs n) = Algebra.atIndex (xs.map scalar) n := by
  rw [weight, eq_correct, bits_map, Algebra.atIndex, List.length_map]

theorem bits_head (d n : Nat) :
    bitsWords (d+1) n = (if n%2 = 1 then one else zero) :: bitsWords d (n/2) := by
  simp only [bitsWords, List.range_succ_eq_map, List.map_cons, List.map_map, Nat.testBit_zero,
    decide_eq_true_eq, Function.comp_def, Nat.testBit_succ]

theorem product_start (xs : List E) (a b : E) :
    xs.foldl times (times a b) = times a (xs.foldl times b) := by
  induction xs generalizing b with
  | nil => rfl
  | cons x xs ih => rw [List.foldl_cons, List.foldl_cons, times_assoc, ih]

theorem weight_cons (x : E) (xs : List E) (n : Nat) :
    weight (x::xs) n =
    times (if n%2=0 then plus one x else x) (weight xs (n/2)) := by
  simp only [weight, eqWords, List.length_cons, bits_head, List.zipWith_cons_cons, List.foldl_cons]
  rw [one_times]
  generalize List.zipWith _ _ _ = terms
  have start (a : E) : terms.foldl times a = times a (terms.foldl times one) := by
    rw [← product_start, times_one]
  rw [start]
  rcases Nat.mod_two_eq_zero_or_one n with h|h
  · simp [h, plus_zero]
  · simp only [h, ite_true, show ¬1=0 by decide, ite_false]
    rw [plus_comm one x, plus_assoc, plus_self, plus_zero]

theorem even_weight (x : E) (xs : List E) (n : Nat) :
    weight (x::xs) (2*n) = times (plus one x) (weight xs n) := by
  rw [weight_cons, show 2*n%2=0 by omega, show 2*n/2=n by omega, ite_eq_left rfl]

theorem odd_weight (x : E) (xs : List E) (n : Nat) :
    weight (x::xs) (2*n+1) = times x (weight xs n) := by
  rw [weight_cons, show (2*n+1)/2=n by omega, ite_eq_right (by omega)]

def prefixWeight (xs : List E) (n : Nat) : E :=
  ((List.range n).map (weight xs)).foldl plus zero

theorem prefix_eq (xs : List E) (n : Nat) :
    scalar (prefixWeight xs n) =
      Algebra.sum ((List.range n).map (Algebra.atIndex (xs.map scalar))) := by
  rw [prefixWeight, sum_eq, zero_scalar, List.map_map]
  simp only [Algebra.sum, Function.comp_def, weight_eq]

theorem prefix_step (xs : List E) (n : Nat) :
    prefixWeight xs (n+1) = plus (prefixWeight xs n) (weight xs n) := by
  simp only [prefixWeight, List.range_succ, List.map_append, List.foldl_append,
    List.map_cons, List.map_nil, List.foldl_cons, List.foldl_nil]

theorem times_left (a b c : E) : times (plus a b) c = plus (times a c) (times b c) := by
  rw [times_comm, times_plus, times_comm c a, times_comm c b]

theorem prefix_pairs (x : E) (xs : List E) (n : Nat) :
    prefixWeight (x::xs) (2*n) = prefixWeight xs n := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [show 2*(n+1)=2*n+1+1 by omega, prefix_step, prefix_step, odd_weight, even_weight, ih,
      times_left, one_times, plus_assoc, plus_assoc, plus_self, plus_zero, prefix_step]

theorem prefix_full (xs : List E) : prefixWeight xs (2^xs.length) = one := by
  induction xs with
  | nil =>
    change plus zero one = one
    rw [plus_comm, plus_zero]
  | cons x xs ih =>
    rw [List.length_cons, pow_succ, Nat.mul_comm, prefix_pairs, ih]
end
end ScalarBridge
