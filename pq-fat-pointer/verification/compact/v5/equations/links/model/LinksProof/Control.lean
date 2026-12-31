module
public import LinksTape.Delayed
public import Coeff.Views
public import VerifyTape.Read
public import LinksProof.Plan
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round dot fold mle)
open Compact.Portable Compact.Portable.NativeInitial
open RustPackDot (value)
noncomputable section
set_option maxRecDepth 2600
set_option maxHeartbeats 2000000

abbrev F := ops.F192
abbrev V := alloc.vec.Vec F
abbrev Reply := core.result.Result (V × F) ops.VerifierError
abbrev ReadReply := Result (Reply × ops.Transcript)
abbrev Eval (α : Type) := core.ops.function.FnOnce α (Slice F)
  (core.result.Result (F × Array F 18#usize) ops.VerifierError)

def continueWith {α : Type} (result : core.result.Result α ops.VerifierError) (t : ops.Transcript)
    (next : α → ReadReply) : ReadReply := do
  let branch ← core.result.Result.Insts.CoreOpsTry.branch result
  match branch with
  | .Continue data => next data
  | .Break residual =>
    let out ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
      (V × F) (core.convert.FromSame ops.VerifierError) residual
    ok (out,t)

theorem continueGood {α : Type} (data : α) (t : ops.Transcript) (next : α → ReadReply) :
    continueWith (.Ok data) t next = next data := by
  simp [continueWith,core.result.Result.Insts.CoreOpsTry.branch]

theorem continueBad {α : Type} (error : ops.VerifierError) (t : ops.Transcript) (next : α → ReadReply) :
    continueWith (.Err error) t next = ok (.Err error,t) := by
  simp [continueWith,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual]

def works {α : Type} (evaluator : Eval α) (t : ops.Transcript) (log : Usize) (env : α) : ReadReply := do
  let (r,t₁) ← read_rounds t log
  continueWith r t₁ fun rounds => do
    let p ← reversed_point rounds.deref
    let initial ← evaluator.call_once env p.deref
    continueWith initial t₁ fun cw =>
      let (c,w) := cw
      do
      let claim ← fold_rounds rounds.deref c
      let (r,t₂) ← ops.Transcript.next_scalars t₁ 32#usize
      continueWith r t₂ fun last => do
        let first ← alloc.vec.Vec.index (core.slice.index.SliceIndexRangeToUsizeSlice ops.E) last ⟨IO⟩
        let actual ← ops.packed_dot
          (verify_dot.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) w.to_slice first ()
        let test ← ops.F192.Insts.CoreCmpPartialEqF192.eq claim actual
        if test then
          let (small,t₃) ← ops.samples t₂ 5#usize
          let weights ← ops.eq_table_checked small.deref
          let opening ← ops.packed_dot
            (verify_dot.closure_1.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) weights.deref last.deref ()
          let zero ← ops.F192.ZERO
          let pad := (Array.repeat 3#usize zero).to_slice
          let lower ← alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone small pad
          let extended ← alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone lower p.deref
          ok (.Ok (extended,opening),t₃)
        else ok (.Err 1#u8,t₂)

theorem works_exact {α : Type} (evaluator : Eval α) (t : ops.Transcript) (log : Usize) (env : α) :
    verify_dot evaluator t log env = works evaluator t log env := by
  unfold verify_dot works continueWith
  simp only [lift,bind_ok]
  repeat' first
    | (apply congrArg (Aeneas.Std.bind _); funext event
       try (cases event <;> rfl))
    | (split <;> try rfl)

theorem dotIn {α : Type} (evaluator : Eval α) (w : Slice F) (v : Slice ops.E) :
    spec (ops.packed_dot (verify_dot.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) w v ())
      fun out => value out = dot (w.val.map value) (v.val.map wordValue) :=
  RustPackDot.packed_dot_exact
    (verify_dot.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) fromWords () (fun _ => rfl) w v

theorem dotOut {α : Type} (evaluator : Eval α) (w : Slice F) (v : Slice ops.E) :
    spec (ops.packed_dot (verify_dot.closure_1.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) w v ())
      fun out => value out = dot (w.val.map value) (v.val.map wordValue) :=
  RustPackDot.packed_dot_exact
    (verify_dot.closure_1.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator) fromWords () (fun _ => rfl) w v

end
end RustLinksTape
