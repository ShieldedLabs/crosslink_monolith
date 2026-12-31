module
public import Lookup.Terms
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

structure Reads (rand : Array Nat) (col : Algebra.Point) (ev : Array Nat) (k : Nat)
    (r e : Row → E) (c : Col → E) : Prop where
  random : ∀ i : Row, rand[561*k+i.val]? = some (scalar (r i))
  eq : ∀ i : Row, ev[561*k+i.val]? = some (scalar (e i))
  cols : ∀ j : Col, col[j.val]? = some (scalar (c j))

def attach (s : Totals) (seen : Array Nat) : Frame := (s.1,s.2,seen)

theorem mul (x y : E) : Algebra.mul (scalar x) (scalar y) = scalar (x*y) :=
  (times_scalar x y).symm

theorem insert (a : Values) (i b : Col) (v : E) :
    (a.set i.val (a.get i ^^^ scalar v)).get b =
      (a.get b ^^^ scalar (hit b i * v)) := by
  have z : scalar (0:E) = 0 := rfl
  by_cases h : b = i
  · subst b
    simp [Vector.get_eq_getElem,hit]
  · have ne : i.val ≠ b.val := fun eq => h (Fin.ext eq.symm)
    simp [Vector.get_eq_getElem,hit,h,z,ne]

theorem fixed_change (s : Totals) (i : Col) (a b : E) :
    (s.1.set i.val (s.1.get i ^^^ scalar a),s.2 ^^^ scalar b) =
      applyAmount s (b,fun j => hit j i * a) := by
  apply Prod.ext
  · apply Vector.ext
    intro j hj
    have h := insert s.1 i ⟨j,hj⟩ a
    simp only [applyAmount,Vector.getElem_ofFn]
    exact h
  · rfl

theorem copy_change (s : Totals) (i j : Col) (a b : E) :
    let t := s.1.set i.val (s.1.get i ^^^ scalar a)
    (t.set j.val (t.get j ^^^ scalar b),s.2) =
      applyAmount s (0,fun k => hit k i * a + hit k j * b) := by
  intro t
  apply Prod.ext
  · apply Vector.ext
    intro k hk
    have h := insert t j ⟨k,hk⟩ b
    dsimp only [t] at h
    rw [insert s.1 i ⟨k,hk⟩ a,Nat.xor_assoc,←plus_eq] at h
    simp only [applyAmount,Vector.getElem_ofFn]
    exact h
  · change s.2 = s.2 ^^^ scalar (0:E)
    rw [show scalar (0:E) = 0 by rfl,Nat.xor_zero]

variable {rand ev : Array Nat} {col : Algebra.Point} {k : Nat}
    {r e : Row → E} {c : Col → E}

theorem step_clear (h : Reads rand col ev k r e c) (x : Word) (s : Totals)
    (m : Array Nat) (hm : m.size = 561) (hx : clear m x) :
    rule rand col ev k (assignment x) (attach s m) =
      some (.yield (attach (applyAmount s (delta r e c x)) (flagged m x))) := by
  cases x with
  | fix i j v =>
    change (wordAt m i).testBit j.val = false at hx
    have eq := congrArg (fun t => attach t (flagged m (.fix i j v)))
      (fixed_change s j (r i * c j * e i) (r i * c j * v))
    simpa [rule,assignment,attach,word_read _ i hm,hx,Algebra.colIx,j.isLt,
      h.random,h.cols,h.eq,mul,delta,Wire.row,Wire.col,flagged,_root_.guard] using
      (congrArg (fun t => some (ForInStep.yield t)) eq)
  | copy i j src lane =>
    change (wordAt m i).testBit j.val = false at hx
    have eq := congrArg (fun t => attach t (flagged m (.copy i j src lane)))
      (copy_change s j (output lane) (r i * c j * e i) (r i * c j * e src))
    simpa [rule,assignment,attach,word_read _ i hm,hx,Algebra.colIx,j.isLt,show 14 + lane.val < 18 by omega,
      h.random,h.cols,h.eq,mul,delta,output,Wire.row,Wire.col,flagged,_root_.guard] using
      (congrArg (fun t => some (ForInStep.yield t)) eq)

theorem step_bad (rand ev : Array Nat) (col : Algebra.Point) (k : Nat) (x : Word) (s : Totals)
    (m : Array Nat) (hm : m.size = 561) (hx : ¬ clear m x) :
    rule rand col ev k (assignment x) (attach s m) = none := by
  have bad : (wordAt m x.row).testBit x.col.val = true := Bool.eq_true_of_not_eq_false hx
  have same : (assignment x).call = x.row.val := by cases x <;> rfl
  have same' : (assignment x).col = x.col.val := by cases x <;> rfl
  simp [rule,attach,same,same',word_read _ _ hm,bad,_root_.guard]
end
end RustEval.Lookup
