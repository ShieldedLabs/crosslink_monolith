module
public import WhirCheckRows

/-! Adapter for the checked host's pure arithmetic methods. The roots,
    queries and rows are all obtained from the external reader callbacks.
    Only delayed closures, the final point and the basis remain in Glue. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads WhirBatch WhirDispatch WhirHost
set_option maxHeartbeats 1900000
set_option maxRecDepth 2100

variable {S Err D : Type}

/-- The two require calls return precisely the host's two errors. -/
def driver (badSize : Err) (r : Driver S Err E VectorE D Indices Rows)
    (m : Image S Err VectorE D Indices Rows) : Driver S Err E VectorE D Indices Rows :=
  { WhirBatch.native (adapter S) r with
    add := RustField.add
    mul := RustField.mul
    eval := eval badSize
    check_rows := fun first mu xs alphas qs ys => do
      let accepts ← checked_fold.check_rows first mu xs.deref alphas.deref qs.deref ys.deref
      ok (if accepts then .Ok () else .Err m.badRows)
    terminal := fun a b => do
      let wrong ← core.cmp.PartialEq.ne.trait_default field.E.Insts.CoreCmpPartialEqE a b
      ok (if wrong then .Err m.badTerminal else .Ok ()) }

theorem equations (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (badSize : Err) (r : Driver S Err E VectorE D Indices Rows)
    (m : Image S Err VectorE D Indices Rows) (first : Log) (basis : Weight)
    (pending : Glue (driver badSize r m) (shapeImage m) (shape k) first basis) :
    Equations (driver badSize r m) (shapeImage m) (shape k) first basis := by
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  have batch := signers k lo hi r m
  refine ⟨⟨batch.powers,batch.batch⟩,pending,WhirArithmetic.Field.native _ rfl rfl,?_,?_,?_⟩
  · intro n residual xs qs ys a v level last hn hr size folds indices ordered
    obtain ⟨i,hv⟩ := List.mem_iff_getElem?.mp level
    have small : n.val ≤ 5 := by
      rw [hn]
      exact ((ReaderLevel.level_bounds (shape k) i v range width hv).2.2.2.2.2.2 last).1
    have seen := check (row Unit _ range width) level n hn small residual xs folds
      qs ys a hr size indices ordered
    simp only [driver,seen,bind_ok]
    rfl
  · exact eval_ok badSize
  · intro x y
    have same : (scalar y == scalar x) = (scalar x == scalar y) := by
      rw [Bool.eq_iff_iff,beq_iff_eq,beq_iff_eq,eq_comm]
    simp only [driver,mismatch,bind_ok,same]
    cases scalar x == scalar y <;> rfl

end Compact.Portable.WhirFold
