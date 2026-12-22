module
public import Batch.Bridge
@[expose] public section
namespace RustBatch
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge FlatProtocol
noncomputable section

def eqSuffix (xs ys : List E) (acc : E) : E :=
  (List.zipWith (fun a b => plus (plus one a) b) xs ys).foldl times acc

theorem eq_loop (l r : Slice E) (acc : E) (i : Usize) (n : Nat)
    (shape : l.val.length = r.val.length) (remaining : i.val + n = l.val.length) :
    spec (claim_eq_loop one l r acc i) fun out =>
      out = eqSuffix (l.val.drop i.val) (r.val.drop i.val) acc := by
  induction n generalizing acc i with
  | zero =>
    rw [claim_eq_loop.eq_def]
    have stop : ¬ i < l.len := by
      change ¬ i.val < l.len.val
      scalar_tac
    have endL : i.val = l.val.length := by omega
    simp [stop, endL, eqSuffix, spec_ok]
  | succ n ih =>
    rw [claim_eq_loop.eq_def]
    have go : i < l.len := by
      change i.val < l.len.val
      scalar_tac
    rw [ite_eq_left go]
    have lhs : i.val < l.val.length := by omega
    have rhs : i.val < r.val.length := by omega
    apply spec_bind (Slice.index_usize_spec l i lhs)
    intro x hx
    simp only [field.E.Insts.CoreOpsArithAddEE.add, add_ok, bind_ok]
    apply spec_bind (Slice.index_usize_spec r i rhs)
    intro y hy
    simp only [field.E.Insts.CoreOpsArithMulAssignE.mul_assign,
      mul_ok, bind_ok]
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro j hj
    change j.val = i.val + 1 at hj
    apply spec_mono (ih _ j (by omega))
    intro out ho
    rw [ho, List.drop_eq_getElem_cons lhs, List.drop_eq_getElem_cons rhs]
    simp only [eqSuffix, List.zipWith_cons_cons, List.foldl_cons, hj, hx, hy]

theorem claim_eq_exact (l r : Slice E) (shape : l.val.length = r.val.length) :
    spec (claim_eq l r) fun out => scalar out = Algebra.eq (l.val.map scalar) (r.val.map scalar) := by
  unfold claim_eq
  have eq : l.len = r.len := UScalar.eq_of_val_eq (by simp [shape])
  apply spec_bind ((spec_massert (P := fun _ => True) _).mpr ⟨eq, trivial⟩)
  intro _ _
  simp only [field.E.ONE, bind_ok]
  apply spec_mono (eq_loop l r one 0#usize l.val.length shape (by simp))
  intro out ho
  rw [ho]
  exact eq_correct l.val r.val

end
end RustBatch
