module
public import WhirK

/-! The exact chain used by K::inv on all inputs, zero included.
    This is a computational equality with the independent loop. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std ScalarBridge FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1500000
set_option maxRecDepth 2400
noncomputable section

def sq (x : U64) : Nat → U64
  | 0 => x
  | n+1 => square (sq x n)

def inverse (x : U64) : U64 :=
  let t1 := x
  let t2 := product (sq t1 1) t1
  let t3 := product (sq t2 1) t1
  let t6 := product (sq t3 3) t3
  let t12 := product (sq t6 6) t6
  let t24 := product (sq t12 12) t12
  let t48 := product (sq t24 24) t24
  let t60 := product (sq t48 12) t12
  let t63 := product (sq t60 3) t3
  sq t63 1

private def iterate (x : U64) : Nat → U64
  | 0 => 1#u64
  | n+1 => product (square (iterate x n)) x

private theorem combine (x : U64) (a b : Nat) :
    product (sq (iterate x a) b) (iterate x b) = iterate x (a+b) := by
  induction b with
  | zero => rw [sq,iterate,product_one,Nat.add_zero]
  | succ b ih =>
    rw [sq,iterate,Nat.add_succ,iterate,←product_assoc,←square_product,ih]

private theorem chain (x : U64) : inverse x = square (iterate x 63) := by
  have base : iterate x 1 = x := by
    rw [iterate,iterate,square,product_one]
    apply word_inj
    rw [word_product,word_one,one_times]
  calc
    inverse x = inverse (iterate x 1) := by rw [base]
    _ = square (iterate x 63) := by
      simp only [inverse,combine,Nat.reduceAdd]
      rfl

private theorem prefix_eq (x : U64) (n : Nat) (bound : n ≤ 63) :
    (List.range n).foldl
      (fun a i => mul (mul a a) (if i == 63 then 1 else x.val)) 1 = (iterate x n).val := by
  induction n with
  | zero => rfl
  | succ i ih =>
    rw [List.range_succ,List.foldl_append,List.foldl_cons,List.foldl_nil,ih (by omega),
      iterate,product_eq,square_eq,ite_eq_right (by simpa using show i ≠ 63 by omega)]

theorem inverse_eq (x : U64) : (inverse x).val = Algebra.inverse x.val := by
  rw [chain,square_eq,Algebra.inverse,List.range_succ,List.foldl_append,
    List.foldl_cons,List.foldl_nil,prefix_eq x 63 (by decide)]
  have unit := product_eq (square (iterate x 63)) 1#u64
  rw [product_one,square_eq] at unit
  exact unit

end
end Compact.Portable.WhirGlue
