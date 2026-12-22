module
public import RustField.Unit
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset
noncomputable section

/-- Only the previously proved arithmetic laws for the represented words. -/
scoped instance : CommSemiring E where
  zero := zero
  one := one
  add := plus
  mul := times
  nsmul := @nsmulRec E ⟨zero⟩ ⟨plus⟩
  add_assoc := plus_assoc
  add_comm := plus_comm
  zero_add x := (plus_comm _ _).trans (plus_zero x)
  add_zero := plus_zero
  mul_assoc := times_assoc
  mul_comm := times_comm
  one_mul := one_times
  mul_one := times_one
  left_distrib := times_plus
  right_distrib a b c := by
    change times (plus a b) c = plus (times a c) (times b c)
    rw [times_comm, times_plus, times_comm c a, times_comm c b]
  zero_mul x := (times_comm _ _).trans (times_zero x)
  mul_zero := times_zero

abbrev Store := Nat → Nat → E

def dot (n : Nat) (a v : Store) : E :=
  ∑ i ∈ range n, ∑ j ∈ range 32, a i j * v i j

def incr (a : Store) (i j : Nat) (w : E) : Store := fun r c =>
  a r c + if r = i then if c = j then w else 0 else 0

theorem dot_incr (a v : Store) (n i j : Nat) (w : E) (hi : i < n) (hj : j < 32) :
    dot n (incr a i j w) v = dot n a v + w * v i j := by
  simp only [dot, incr, add_mul, sum_add_distrib]
  congr 1
  rw [sum_eq_single_of_mem i (mem_range.mpr hi)]
  · simp only [ite_true, ite_mul, zero_mul, sum_ite_eq', mem_range, hj]
  · intro k _ hk
    simp [hk]

/-- Ascending bit loop, including aliasing of destinations. -/
def visit {α : Type} (n : Nat) (f : Nat → α → α) (a : α) : α :=
  (List.range n).foldl (fun acc j => f j acc) a

theorem dot_visit (n k : Nat) (f : Nat → Store → Store) (v a : Store) (cost : Nat → E)
    (h : ∀ j, j < k → ∀ b, dot n (f j b) v = dot n b v + cost j) :
    dot n (visit k f a) v = dot n a v + ∑ j ∈ range k, cost j := by
  induction k with
  | zero => simp [visit]
  | succ k ih =>
    have t : visit (k+1) f a = f k (visit k f a) := by
      simp [visit, List.range_succ]
    rw [t, h k (by omega), ih (fun j hj => h j (by omega)), sum_range_succ, add_assoc]

end
end FlatTranspose
