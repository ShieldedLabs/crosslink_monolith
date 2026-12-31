module
public import RustActive.Prefix
@[expose] public section
namespace ScalarBridge
noncomputable section

/-- Boundary scan from HashSelector specialized to represented values.
The machine operations already have associativity and distributivity.
This identity does not require assuming a field instance on UInt triples. -/
def advance (n : Nat) (v x : E) : E :=
  if n % 2 = 0 then times (plus one x) v else plus (plus one x) (times x v)

def scan : List E → Nat → E → E
  | [], _, v => v
  | x :: xs, n, v => scan xs (n/2) (advance n v x)

/-- The accumulator is the value at the first unfilled position.
The terms strictly below that position have coefficient one. -/
theorem scan_eq (xs : List E) (n : Nat) (v : E) (h : n < 2^xs.length) :
    scan xs n v = plus (prefixWeight xs n) (times v (weight xs n)) := by
  induction xs generalizing n v with
  | nil =>
    have hn : n = 0 := by simpa using h
    subst n
    change v = plus zero (times v one)
    rw [times_one, plus_comm, plus_zero]
  | cons x xs ih =>
    rw [List.length_cons, pow_succ] at h
    rw [scan, ih _ _ (by omega)]
    rcases Nat.mod_two_eq_zero_or_one n with even|odd
    · rw [advance, ite_eq_left even, weight_cons, ite_eq_left even,
        ← prefix_pairs x xs (n/2), show 2*(n/2)=n by omega,
        times_comm (plus one x) v, times_assoc]
    · rw [advance, ite_eq_right (by omega), weight_cons, ite_eq_right (by omega)]
      have prefix_odd : prefixWeight (x::xs) n =
          plus (prefixWeight xs (n/2)) (times (plus one x) (weight xs (n/2))) := by
        conv => lhs; rw [show n=2*(n/2)+1 by omega, prefix_step, prefix_pairs, even_weight]
      rw [prefix_odd, times_left, plus_assoc, times_comm x v, times_assoc]

theorem active_sum (xs : List E) (n : Nat) (h : n ≤ 2^xs.length) :
    (if n = 2^xs.length then one else scan xs n zero) = prefixWeight xs n := by
  rcases h.eq_or_lt with he|hl
  · rw [he, ite_eq_left rfl, prefix_full]
  · rw [ite_eq_right hl.ne, scan_eq xs n zero hl, times_comm zero, times_zero, plus_zero]
end
end ScalarBridge
