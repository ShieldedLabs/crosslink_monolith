module
public import FlatTranspose.Scalar
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset FlatProtocol
noncomputable section

def gateStep (rho beta : Nat) (p : List Nat)
    (acc : Nat × Nat) (item : Algebra.Gate × Nat) : Nat × Nat :=
  let (power,total) := acc
  let ((x,y,z),i) := item
  let w := (Algebra.mul power (x ^^^ Algebra.mul (Algebra.mul beta beta) z)) ^^^ Algebra.mul beta y
  (Algebra.mul power rho, total ^^^ Algebra.mul ((Algebra.eqTable p)[i]?.getD 0) w)

def gateLoop (rho beta : Nat) (p : List Nat) (gs : List Algebra.Gate) : Nat :=
  (gs.zipIdx.foldl (gateStep rho beta p) (1,0)).2

def memTerm (beta : Nat) (mem : List Nat) (row : Array Nat) (i : Nat) : Nat :=
  let factor := Algebra.mul (Algebra.mul (Algebra.mul beta beta) beta) (if i%2=0 then 1 else beta)
  Algebra.mul (Algebra.mul (Algebra.atIndex mem (i/2)) factor)
    (Algebra.poly (row.extract (64*i) (64*(i+1))).toList 2)

theorem gate_split (rho beta : Nat) (p mem : List Nat) (row : Array Nat) (active : Nat) :
    Algebra.gateMap rho p mem beta row active =
      (gateLoop rho beta p (Algebra.circuit row active).toList ^^^
        Algebra.sum ((List.range 18).map (memTerm beta mem row))) := by
  have h (x : Nat) (xs : List Nat) : xs.foldl (· ^^^ ·) x = (x ^^^ Algebra.sum xs) := by
    rw [Algebra.sum, ← List.foldl_assoc (op := fun x y : Nat => x ^^^ y), Nat.xor_zero]
  rw [← h, List.foldl_map, gateLoop, ← Array.toList_zipIdx, Array.foldl_toList (gateStep rho beta p), List.range_eq_range']
  simp only [Algebra.gateMap, Array.forIn_pure_yield_eq_foldl, Std.Legacy.Range.forIn_eq_forIn_range',
    List.forIn_pure_yield_eq_foldl, Id.run_pure, pure_bind, beq_iff_eq]
  rfl

def readTriple (g : Triple) : Algebra.Gate := (scalar g.x,scalar g.y,scalar g.z)

def charge (w : Weights) (i : Nat) (gs : List Triple) : E :=
  ((gs.zipIdx i).map fun (g,j) => product (w j) g).sum

theorem charge_cons (w : Weights) (i : Nat) (g : Triple) (gs : List Triple) :
    charge w i (g::gs) = product (w i) g + charge w (i+1) gs := by
  simp [charge, List.zipIdx_cons]

theorem charge_append (w : Weights) (i : Nat) (gs hs : List Triple) :
    charge w i (gs++hs) = charge w i gs + charge w (i+gs.length) hs := by
  simp only [charge, List.zipIdx_append, List.map_append, List.sum_append]

theorem charge_correct (p : List E) (rho beta : E) (gs : List Triple)
    (acc : E) (i : Nat) (hi : i+gs.length ≤ 2^p.length) :
    (((gs.map readTriple).zipIdx i).foldl
      (gateStep (scalar rho) (scalar beta) (p.map scalar)) (scalar (rho^i),scalar acc)).2 =
      scalar (acc + charge (gkrWeight (basis p) rho beta) i gs) := by
  induction gs generalizing i acc with
  | nil => simp [charge]
  | cons g gs ih =>
    rw [List.length_cons] at hi
    rw [List.map_cons, List.zipIdx_cons, List.foldl_cons, charge_cons]
    have hs : gateStep (scalar rho) (scalar beta) (p.map scalar)
        (scalar (rho^i),scalar acc) (readTriple g,i) =
        (scalar (rho^(i+1)), scalar (acc + product (gkrWeight (basis p) rho beta i) g)) := by
      rw [pow_succ, s_mul, s_add, gate_scalar _ _ _ _ (by omega)]
      rfl
    rw [hs, ih _ _ (by omega), add_assoc]

theorem gateLoop_correct (p : List E) (rho beta : E) (gs : List Triple)
    (h : gs.length ≤ 2^p.length) :
    gateLoop (scalar rho) (scalar beta) (p.map scalar) (gs.map readTriple) =
      scalar (charge (gkrWeight (basis p) rho beta) 0 gs) := by
  simpa only [gateLoop, pow_zero, s_one, s_zero, zero_add] using
    charge_correct p rho beta gs 0 0 (by omega)

end
end FlatTranspose
