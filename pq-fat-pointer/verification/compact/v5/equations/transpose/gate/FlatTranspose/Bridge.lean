module
public import FlatTranspose.WireList
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset FlatProtocol
noncomputable section

def dense (row : Nat → E) : Array Nat := ((List.range 16384).map fun j => scalar (row j)).toArray

/-- Remaining obligation for the independent imperative evaluator.
Only the ordered forward wires occur here. In particular no weighting,
transpose, power, equality table, or GKR claim occurs in the premise. -/
def ForwardAgrees (arr : Array Nat) (row : Nat → E) (active : E) : Prop :=
  (Algebra.circuit arr (scalar active)).toList = (wireList row active).map readTriple

theorem dense_limb (row : Nat → E) (i : Nat) (hi : i < 18) :
    Algebra.poly ((dense row).extract (64*i) (64*(i+1))).toList 2 = limbPoly row i := by
  rw [dense, Array.toList_extract, List.toList_toArray, List.extract_eq_take_drop,
    ← List.map_drop, ← List.map_take, List.range_eq_range', List.drop_range',
    List.range'_eq_map_range, ← List.map_take, List.take_range]
  rw [show min (64*(i+1)-64*i) (16384-64*i) = 64 by omega]
  simp only [Nat.mul_one, Nat.zero_add, List.map_map, Function.comp_def, limbPoly]

theorem empty_limb (i : Nat) :
    Algebra.poly ((#[] : Array Nat).extract (64*i) (64*(i+1))).toList 2 =
      limbPoly (fun _ => 0) i := by
  rw [limbPoly, ← limb_scalar (fun _ => 0) i]
  simp [Algebra.poly, limbValue, s_zero]

theorem algebra_gateMap (rho beta : E) (p mem : List E) (hp : p.length = 14)
    (arr : Array Nat) (row : Nat → E) (active : E)
    (hf : ForwardAgrees arr row active)
    (hm : ∀ i, i < 18 → Algebra.poly (arr.extract (64*i) (64*(i+1))).toList 2 = limbPoly row i) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta) arr (scalar active) =
    scalar (gateMap (basis p) (basis mem) rho beta row active) := by
  have hc := wire_coverage (gkrWeight (basis p) rho beta) row active
  rw [gate_split, show (Algebra.circuit arr (scalar active)).toList = _ from hf,
    gateLoop_correct _ _ _ _ (by rw [hc.1,hp]; decide), hc.2, gateMap, s_add, memory_scalar]
  refine congrArg₂ (fun x y : Nat => x ^^^ y) rfl ?_
  apply congrArg Algebra.sum
  apply List.map_congr_left
  intro i hi
  rw [memTerm, hm i (List.mem_range.mp hi)]

theorem algebra_bias (rho beta : E) (p mem : List E) (hp : p.length = 14)
    (hf : ForwardAgrees #[] (fun _ => 0) 1) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta) #[] 1 =
      scalar (wiring (basis p) (basis mem) rho beta).2 := by
  rw [bias_correct]
  have h := algebra_gateMap rho beta p mem hp #[] (fun _ => 0) 1 hf (fun i _ => empty_limb i)
  rw [s_one] at h
  exact h

theorem algebra_check (rho beta : E) (p mem : List E) (hp : p.length = 14)
    (point slices : Nat → E)
    (hf : ForwardAgrees (dense (expanded point slices)) (expanded point slices) 0) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta)
      (dense (expanded point slices)) 0 =
    scalar (checkValue (wiring (basis p) (basis mem) rho beta).1 point slices) := by
  rw [check_correct]
  have h := algebra_gateMap rho beta p mem hp (dense (expanded point slices)) (expanded point slices) 0 hf (dense_limb (expanded point slices))
  rw [s_zero] at h
  exact h


def protocolRow (p : List E) (s : List E) : Array Nat :=
  ((List.range 256).flatMap fun i => (s.map scalar).map
    (Algebra.mul (Algebra.atIndex (p.map scalar) i))).toArray

def readSlice (s : List E) (i : Nat) : E := s[i]?.getD 0

theorem point_row (p s : List E) (hs : s.length = 64) :
    protocolRow p s = dense (expanded (basis p) (readSlice s)) := by
  have rows (n : Nat) :
      ((List.range n).flatMap fun i => (s.map scalar).map
        (Algebra.mul (Algebra.atIndex (p.map scalar) i))) =
      ((List.range (n*64)).map fun j => scalar (expanded (basis p) (readSlice s) j)) := by
    induction n with
    | zero => rfl
    | succ n ih =>
      rw [Nat.succ_mul, List.range_succ, List.flatMap_append, ih, List.range_add,
        List.map_append]
      refine congrArg₂ (fun x y : List Nat => x ++ y) rfl ?_
      simp only [List.flatMap_cons, List.flatMap_nil, List.append_nil]
      apply List.ext_getElem
      · simp [hs]
      · intro i hi h
        have hb : i < 64 := by simpa using h
        simp only [List.getElem_map, List.getElem_range, expanded,
          show (n*64+i)/64=n by omega, show (n*64+i)%64=i by omega,
          readSlice, List.getElem?_eq_getElem (show i<s.length by omega), Option.getD_some,
          s_mul, basis_scalar]
  exact congrArg List.toArray (rows 256)

theorem protocol_check (rho beta : E) (p mem point slices : List E) (hp : p.length = 14)
    (hs : slices.length = 64)
    (hf : ForwardAgrees (protocolRow point slices) (expanded (basis point) (readSlice slices)) 0) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta)
      (protocolRow point slices) 0 =
    scalar (checkValue (wiring (basis p) (basis mem) rho beta).1
      (basis point) (readSlice slices)) := by
  rw [point_row _ _ hs] at hf ⊢
  exact algebra_check rho beta p mem hp (basis point) (readSlice slices) hf

end
end FlatTranspose
