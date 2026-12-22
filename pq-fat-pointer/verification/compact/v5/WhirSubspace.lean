module
public import WhirInverse
public import WhirMonomial

/-! Model the triangular layout of subspace_roots. Each pass consumes
    its head, updates the entire remaining layer, and yields the next
    pivot. Host code constructs one extra entry at the upper endpoint.
    The final point zip consumes only the preceding coordinates. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std ScalarBridge FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1300000
set_option maxRecDepth 2100
noncomputable section

def triangular : List U64 → List U64
  | [] => []
  | x::xs => x :: triangular (xs.map fun a => advance a x)
termination_by xs => xs.length
decreasing_by simp

theorem triangular_snoc (xs : List U64) (y : U64) :
    triangular (xs ++ [y]) = triangular xs ++ [(triangular xs).foldl advance y] := by
  match xs with
  | [] => simp [triangular]
  | x::xs =>
    rw [List.cons_append,triangular,List.map_append,List.map_singleton,triangular,
      List.cons_append,List.foldl_cons,triangular_snoc (xs.map fun a => advance a x)]
termination_by xs.length
decreasing_by simp

def roots (n : Nat) : List U64 := triangular ((List.range n).map power)

theorem host_start (mu : Nat) :
    roots (mu+1) = triangular (1#u64 :: (List.range' 1 mu).map power) := by
  rw [roots,List.range_eq_range',List.range'_succ,List.map_cons]
  rfl

theorem roots_succ (n : Nat) :
    roots (n+1) = roots n ++ [(roots n).foldl advance (power n)] := by
  simp only [roots,List.range_succ,List.map_append,List.map_singleton,triangular_snoc]

theorem roots_size (n : Nat) : (roots n).length = n := by
  induction n with
  | zero => simp [roots,triangular]
  | succ n ih => simp [roots_succ,ih]

def pairs (rs : List U64) := rs.map fun r => (r.val,(inverse r).val)

private theorem sweep (rs : List U64) (x : U64) :
    (rs.foldl advance x).val = WhirFold.rootAt (pairs rs) x.val := by
  induction rs generalizing x with
  | nil => rfl
  | cons r rs ih =>
    rw [List.foldl_cons,ih,advance_eq]
    rfl

theorem interpreted (n : Nat) (small : n ≤ 64) : pairs (roots n) = normalizers n := by
  induction n with
  | zero => simp [roots,triangular,pairs,normalizers]
  | succ n ih =>
    have prev := ih (by omega)
    have val : ((roots n).foldl advance (power n)).val =
        WhirFold.rootAt (normalizers n) (2^n) := by
      rw [sweep,prev,power_eq n (by omega)]
    rw [roots_succ,WhirFold.norm_succ]
    unfold pairs at prev ⊢
    rw [List.map_append,List.map_singleton,prev,inverse_eq,val]

def coordinates : List U64 → U64 → List U64
  | [],_ => []
  | root::rs,x => product x (inverse root) :: coordinates rs (advance x root)

theorem coordinates_size (rs : List U64) (q : U64) :
    (coordinates rs q).length = rs.length := by
  induction rs generalizing q with
  | nil => rfl
  | cons _ _ ih => simp [coordinates,ih]

theorem coordinates_eq (rs : List U64) (q : U64) :
    (coordinates rs q).map (·.val) = novel (pairs rs) q.val := by
  rw [WhirFold.factor_order]
  induction rs generalizing q with
  | nil => rfl
  | cons root rs ih =>
    rw [coordinates,List.map_cons,product_eq,ih,advance_eq]
    rfl

theorem extra (rs : List U64) (q y : U64) :
    coordinates (rs ++ [y]) q =
      coordinates rs q ++ [product (rs.foldl advance q) (inverse y)] := by
  induction rs generalizing q with
  | nil => rfl
  | cons root rs ih => rw [List.cons_append,coordinates,ih,coordinates,List.foldl_cons,List.cons_append]

theorem domain (mu : Nat) (small : mu < 64) (q : U64) :
    ((coordinates (roots (mu+1)) q).take mu).map (·.val) = novel (normalizers mu) q.val := by
  have len : (coordinates (roots mu) q).length = mu := (coordinates_size _ _).trans (roots_size _)
  rw [roots_succ,extra,List.take_append_of_le_length (le_of_eq len.symm),
    List.take_of_length_le len.le,coordinates_eq,interpreted _ (by omega)]

end
end Compact.Portable.WhirGlue
