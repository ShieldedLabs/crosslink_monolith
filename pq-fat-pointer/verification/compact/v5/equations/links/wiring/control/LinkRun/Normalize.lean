module
public import Window.Correct
public import FlatLink.Controller
@[expose] public section
namespace LinkRun
open FlatProtocol FlatProtocol.Algebra FlatSpec ScalarBridge RustEval.Lookup FatPointer.Wiring
open scoped FlatTranspose
noncomputable section

def canon (x : Scalar) := scalar (ofScalar x)

theorem mul_canon (x y : Scalar) : Algebra.mul (canon x) y = Algebra.mul x y := by
  rw [← FlatLink.times_raw,canon,ofScalar_scalar,FlatLink.times_raw]

theorem canon_mul (x y : Scalar) : Algebra.mul x (canon y) = Algebra.mul x y := by
  rw [← FlatLink.times_raw,canon,ofScalar_scalar,FlatLink.times_raw]

theorem xored (x : Scalar) : canon (1 ^^^ x) = (1 ^^^ canon x) := by
  rw [canon,FlatLink.cast_xor,plus_eq]
  rfl

theorem table_norm (p : Point) : eqTable (p.map canon) = eqTable p := by
  have h : (eqTable (p.map canon)).toList = (eqTable p).toList := by
    induction p using List.reverseRecOn with
    | nil => rfl
    | append_singleton xs x ih =>
      simp only [eqTable,List.map_append,List.map_cons,List.map_nil,List.foldl_append,
        List.foldl_cons,List.foldl_nil,List.toList_toArray] at ih ⊢
      have f (n : Nat) : Algebra.mul (canon n) = Algebra.mul n := funext (mul_canon n)
      rw [ih,←xored,f,f]
  exact Array.toList_inj.mp h

def asColumns (col : Point) (b : Col) : E := ofScalar (col[b.val]?.getD 0)

theorem columns_norm (col : Point) (h : col.length = 18) :
    columns (asColumns col) = col.map canon := by
  apply List.ext_getElem
  · simp only [columns,List.length_ofFn,List.length_map,h]
  · intro j hj _
    have hj' : j < col.length := by simp only [columns,List.length_ofFn] at hj; omega
    simp only [columns,List.getElem_ofFn,List.getElem_map,canon,asColumns,
      List.getElem?_eq_getElem hj',Option.getD_some]

theorem rule_norm (r e : Array Nat) (col : Point) (k : Nat) :
    rule r (col.map canon) e k = rule r col e k := by
  funext a s
  by_cases h : a.col < col.length
  · simp [rule,List.getElem?_eq_getElem h,canon_mul]
  · simp [rule,List.getElem?_eq_none (show col.length ≤ a.col by omega)]

theorem chunk_norm (r e : Array Nat) (col : Point) :
    chunk r (col.map canon) e = chunk r col e := by
  funext a s
  simp only [chunk,rule_norm]

theorem link_norm (s : Statement) (r : Roster s) (hs : Bytes) (p col q : Point)
    (h : col.length = 18) :
    linkMap s r hs ((p.map ofScalar).map scalar) (columns (asColumns col))
      ((q.map ofScalar).map scalar) = linkMap s r hs p col q := by
  rw [←fold_exact,←fold_exact,columns_norm _ h,List.map_map,List.map_map]
  have eq : scalar ∘ ofScalar = canon := rfl
  rw [eq,table_norm,table_norm]
  simp only [foldPlans,chunk_norm]
end
end LinkRun
