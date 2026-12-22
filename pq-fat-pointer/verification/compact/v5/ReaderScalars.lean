module
import all Init.Control.State
import all Init.Control.Option
public import ReaderBack

/-!
Repeated scalar acquisition. Relate the explicit bounded machine loop to
the translated single-scalar callback before imposing a cursor boundary.
-/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 600000

def repeatRead : Nat → T → List E → Result (Reply (List E))
  | 0, t, values => ok (.Ok values,t)
  | n+1, t, values => do
    let (r,u) ← transcript.Transcript.next_scalar t
    match r with
    | .Err e => ok (.Err e,u)
    | .Ok x => repeatRead n u (values ++ [x])

def listResult (out : Reply (alloc.vec.Vec E)) : Reply (List E) :=
  match out with
  | (.Ok v,u) => (.Ok v.val,u)
  | (.Err e,u) => (.Err e,u)

def eraseVec (p : Result (Reply (alloc.vec.Vec E))) : Result (Reply (List E)) := do
  let out ← p
  ok (listResult out)

theorem loop_repeat (n : Nat) (t : T) (values : alloc.vec.Vec E) (remaining : Usize)
    (count : remaining.val = n) (room : values.val.length + n ≤ Usize.max) :
    eraseVec (transcript.Transcript.next_scalars_loop t values remaining) =
      repeatRead n t values.val := by
  induction n generalizing t values remaining with
  | zero =>
    have done : remaining = 0#usize := UScalar.eq_of_val_eq count
    rw [transcript.Transcript.next_scalars_loop]
    simp [done,eraseVec,repeatRead,listResult]
  | succ n ih =>
    have nz : remaining ≠ 0#usize := by scalar_tac
    obtain ⟨k,sub,eq,_⟩ := found (Usize.sub_spec
      (by scalar_tac : (1#usize).val ≤ remaining.val))
    have kEq : k.val = n := by rw [eq,count,show (1#usize).val = 1 by rfl]; omega
    rw [transcript.Transcript.next_scalars_loop]
    simp [eraseVec,repeatRead,nz]
    congr 1
    funext z
    rcases z with ⟨x | e,u⟩
    · obtain ⟨v,push,entries⟩ := found (alloc.vec.Vec.push_spec values x (by omega))
      have step := ih u v k kEq (by rw [entries,List.length_append]; simp; omega)
      simp [core.result.Result.Insts.CoreOpsTry.branch,push,sub]
      rw [← entries]
      exact step
    · simp [core.result.Result.Insts.CoreOpsTry.branch,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        core.convert.FromSame.from,listResult]

theorem scalars_repeat (t : T) (n : Usize) :
    eraseVec (transcript.Transcript.next_scalars t n) = repeatRead n.val t [] := by
  simpa [transcript.Transcript.next_scalars,alloc.vec.Vec.new] using
    loop_repeat n.val t (alloc.vec.Vec.new E) n rfl (by simp [alloc.vec.Vec.new]; scalar_tac)

end Compact.Portable.ReaderTranscript
