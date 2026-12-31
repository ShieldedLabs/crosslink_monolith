module
import all TapeBufferReader
public import RustCheckedVectors.Funs

/-! Both retained native claim_eq bodies agree for every shape.
    The equal-length case reuses the independent flat basis proof. -/
@[expose] public section
namespace Compact.Portable.WhirVectors
open Aeneas Aeneas.Std Result WP ScalarBridge RustCheckedVectors
set_option maxHeartbeats 1200000
set_option maxRecDepth 1800

theorem same_loop (l r : Slice E) (unit acc : E) (i : Usize) :
    checked_vectors.claim_eq_loop unit l r acc i =
      RustBatch.claim_eq_loop unit l r acc i := by
  rw [checked_vectors.claim_eq_loop,RustBatch.claim_eq_loop]
  split
  · have more : i.val < l.val.length := by assumption
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    simp only [inc,bind_ok,field.E.Insts.CoreOpsArithAddEE.add,
      field.E.Insts.CoreOpsArithMulAssignE.mul_assign]
    have equal : (fun a => checked_vectors.claim_eq_loop unit l r a j) =
        (fun a => RustBatch.claim_eq_loop unit l r a j) :=
      funext (fun a => same_loop l r unit a j)
    rw [equal]
  · rfl
termination_by l.val.length - i.val
decreasing_by omega

theorem same (l r : Slice E) :
    checked_vectors.claim_eq l r = RustBatch.claim_eq l r := by
  simp only [checked_vectors.claim_eq,RustBatch.claim_eq,field.E.ONE,same_loop]

theorem claim_eq (l r : Slice E) (shape : l.val.length = r.val.length) :
    checked_vectors.claim_eq l r = ok (eqWords l.val r.val) := by
  obtain ⟨x,call,h⟩ := TapeBufferReader.found (RustBatch.claim_eq_exact l r shape)
  have eq := scalar_inj _ _ (h.trans (eq_correct l.val r.val).symm)
  rw [same,call,eq]

end Compact.Portable.WhirVectors
