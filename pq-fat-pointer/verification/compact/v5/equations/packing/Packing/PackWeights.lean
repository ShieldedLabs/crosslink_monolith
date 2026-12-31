module
public import FlatProtocol
@[expose] public section
namespace Compact.Packing
open FlatProtocol FlatProtocol.Algebra

private theorem zero_fold (b : Nat) (is : List Nat) :
    is.foldl (fun (p : Nat × Nat) i =>
      let x := p.1
      let reduced := (x <<< 1) % 2^64 ^^^ (if x.testBit 63 then 27 else 0)
      (reduced, if b.testBit i then p.2 ^^^ x else p.2)) (0,0) = (0,0) := by
  induction is with
  | nil => rfl
  | cons i tail ih =>
    simpa [List.foldl_cons] using ih

theorem zero_mul (a : Scalar) : mul 0 a = 0 := by
  have z (b : Nat) : kmul 0 b = 0 := by unfold kmul; rw [zero_fold]
  simp [mul, limb, z]

private theorem zero_rows (p : Point) (n start : Nat) (acc : Scalar) :
    ((List.replicate n (0 : Scalar)).zipIdx start).foldl
      (fun s (x,i) => s ^^^ mul x (atIndex p i)) acc = acc := by
  induction n generalizing start with
  | zero => rfl
  | succ n ih =>
    simp only [List.replicate_succ, List.zipIdx_cons, List.foldl_cons, zero_mul, Nat.xor_zero]
    exact ih _

theorem mle_pad (xs p : Point) (n : Nat) :
    mle (xs ++ List.replicate n 0) p = mle xs p := by
  simp only [mle, sum, List.zipIdx_append, List.map_append, List.foldl_append, List.foldl_map]
  apply zero_rows

/-- Same coefficient order as the three populated strips in packing.rs. -/
def strips (groups block : Nat) (point : Point) : Point :=
  (List.range (3 * groups)).map fun i =>
    mul (atIndex (point.drop (8 + block)) (i % groups))
      (atIndex ((point.drop 6).take 2) (i / groups))

def coefficients (groups block high : Nat) (point : Point) : Point :=
  let populated := strips groups block point
  populated ++ List.replicate (2^high - populated.length) 0

theorem weight (groups block high : Nat) (point query : Point) :
    mle (coefficients groups block high point) query = mle (strips groups block point) query :=
  mle_pad _ _ _

theorem size (groups block high : Nat) (point : Point) (room : 3 * groups ≤ 2^high) :
    (coefficients groups block high point).length = 2^high := by
  simp [coefficients, strips]
  omega

end Compact.Packing
