module
import all TapeBufferReader
public import WhirDispatch
public import RustField.Assoc

/-!
Arithmetic and ordering of the checked WHIR controller's two delayed
weights per advance. Both updates use the same scalar, and the query
coefficient is its square. The native vector appends two closures and
the independent verifier prepends one combined weight. The invariant
is pointwise on all representable complete terminal points.
-/
@[expose] public section
namespace Compact.Portable.WhirArithmetic
open Aeneas Aeneas.Std Result WP FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustChecked ScalarBridge
set_option maxHeartbeats 1500000
set_option maxRecDepth 1800

variable {S Err P D Q W : Type}

structure Field (r : Driver S Err E P D Q W) : Prop where
  add : ∀ a b, r.add a b = ok (plus a b)
  mul : ∀ a b, r.mul a b = ok (times a b)

theorem Field.native (r : Driver S Err E P D Q W)
    (ha : r.add = RustField.add) (hm : r.mul = RustField.mul) : Field r :=
  ⟨by rw [ha]; exact add_ok, by rw [hm]; exact mul_ok⟩

private theorem plus_assoc (a b c : E) : plus (plus a b) c = plus a (plus b c) := by
  rw [←ofScalar_scalar (plus (plus a b) c),←ofScalar_scalar (plus a (plus b c))]
  simp only [plus_eq,Nat.xor_assoc]

noncomputable section

/-- Multiplying by the common scalar twice is identical to multiplying
    by its square, with no assumptions on the scalar or its inverse. -/
theorem regroup (t a b : E) :
    plus (times t a) (times (times t t) b) = times t (plus a (times t b)) := by
  rw [times_assoc,times_plus]

theorem update (r : Driver S Err E P D Q W) (ops : Field r)
    (folded lambda ood batched : E) :
    checked.update r folded lambda ood batched =
      ok (plus folded (times lambda (plus ood (times lambda batched))), times lambda lambda) := by
  simp only [checked.update,ops.mul,ops.add,bind_ok,plus_assoc,regroup]

abbrev Pending := E × (Point → E)
def entry (p : Point) (d : Pending) : E × E := (d.1, d.2 p)
def contribution (p : Point) (d : Pending) : E := times d.1 (d.2 p)

def ValidPoint (n : Nat) (p : Point) : Prop :=
  p.length = n ∧ ∀ x ∈ p, x < 2^192

def Tracks (n : Nat) (ds : List Pending) (ws : List Weight) : Prop :=
  ∀ p, ValidPoint n p →
    Algebra.sum ((ds.map (contribution p)).map scalar) = Algebra.sum (ws.map (· p))

theorem empty (n : Nat) : Tracks n [] [] := fun _ _ => rfl

private theorem sum_from (xs : Point) (a : Scalar) :
    xs.foldl (· ^^^ ·) a = (a ^^^ Algebra.sum xs) := by
  induction xs generalizing a with
  | nil => simp [Algebra.sum]
  | cons x xs ih =>
    unfold Algebra.sum
    rw [List.foldl_cons,List.foldl_cons,ih,ih (0 ^^^ x)]
    simp only [Nat.zero_xor,Nat.xor_assoc]

/-- Pairing the two newly appended closures corresponds to one more
    prepended specification weight, on every admissible full point. -/
theorem append_pair (n : Nat) (ds : List Pending) (ws : List Weight) (prev : Tracks n ds ws)
    (t : E) (u v : Point → E) (a b : Point → Scalar)
    (hu : ∀ p, ValidPoint n p → scalar (u p) = a p)
    (hv : ∀ p, ValidPoint n p → scalar (v p) = b p) :
    Tracks n (ds ++ [(t,u),(times t t,v)])
      ((fun p => Algebra.mul (scalar t) (a p ^^^ Algebra.mul (scalar t) (b p))) :: ws) := by
  intro p h
  let earlier := (ds.map (contribution p)).map scalar
  change Algebra.sum _ = Algebra.sum (_ :: _)
  simp only [List.map_append,List.map_cons,List.map_nil,Algebra.sum,List.foldl_append,List.foldl_cons,
    List.foldl_nil,Nat.zero_xor]
  rw [sum_from (ws.map (· p))]
  change (Algebra.sum earlier ^^^ scalar (times t (u p)) ^^^ scalar (times (times t t) (v p))) = _
  rw [Nat.xor_assoc,←plus_eq,regroup,times_scalar,plus_eq,times_scalar,hu p h,hv p h]
  exact (congrArg (fun x => x ^^^ _) (prev p h)).trans (Nat.xor_comm _ _)

/-- Only the actual lookup and vector-length interface of the native
    closure storage. Evaluation is supplied independently of the sum. -/
structure Lookup (r : Driver S Err E P D Q W) (s : S) (point : P)
    (ds : List Pending) (p : Point) : Prop where
  size : ∃ n, r.glue_count s = ok n ∧ n.val = ds.length
  get : ∀ (i : Usize) (d : Pending), ds[i.val]? = some d → r.weight s i point = ok (entry p d)

private theorem weight_loop (r : Driver S Err E P D Q W) (ops : Field r)
    (s : S) (point : P) (ds : List Pending) (p : Point)
    (read : Lookup r s point ds p) (i : Usize) (acc : E) :
    checked.terminal_weight_loop r s point acc i =
      ok (((ds.drop i.val).map (contribution p)).foldl plus acc) := by
  obtain ⟨n,count,size⟩ := read.size
  rw [checked.terminal_weight_loop]
  simp only [count,bind_ok]
  split
  · have pos : i.val < ds.length := by scalar_tac
    have fits : i.val + 1 ≤ Usize.max := by scalar_tac
    obtain ⟨j,increment,step⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) fits)
    change j.val = i.val + 1 at step
    have get := read.get i _ (List.getElem?_eq_getElem pos)
    simp only [get,entry,bind_ok,uncurry_apply_pair,ops.mul,ops.add,increment,
      List.drop_eq_getElem_cons pos,List.map_cons,List.foldl_cons,←step]
    exact weight_loop r ops s point ds p read j _
  · have done : ds.length ≤ i.val := by scalar_tac
    rw [List.drop_eq_nil_of_le done]
    rfl
termination_by ds.length - i.val
decreasing_by omega

theorem terminal_weight (r : Driver S Err E P D Q W) (ops : Field r)
    (s : S) (point : P) (ds : List Pending) (p : Point)
    (read : Lookup r s point ds p) (n : Nat) (good : ValidPoint n p)
    (ws : List Weight) (hist : Tracks n ds ws)
    (basis : Weight) (head : E) (initial : r.basis s point 6#usize = ok head)
    (spec : scalar head = basis (p.drop 6 ++ p.take 6)) :
    ∃ w, checked.terminal_weight r s point 6#usize = ok w ∧
      scalar w = (basis (p.drop 6 ++ p.take 6) ^^^ Algebra.sum (ws.map (· p))) := by
  refine ⟨(ds.map (contribution p)).foldl plus head,?_,?_⟩
  · simp only [checked.terminal_weight,initial,bind_ok,weight_loop r ops s point ds p read]
    rfl
  · rw [sum_eq,sum_from,spec,hist p good]

end
end Compact.Portable.WhirArithmetic
