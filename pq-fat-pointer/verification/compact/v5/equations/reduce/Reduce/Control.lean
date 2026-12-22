module
public import Reduce.Batching
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP
noncomputable section
set_option maxHeartbeats 750000
set_option maxRecDepth 2400

abbrev Reply := core.result.Result (Opening Basis) ops.Error

def step {α : Type} (body : Step α) (next : α → rc → Result Reply) : Result Reply := do
  let (result,t) ← body
  let outcome ← core.result.Result.Insts.CoreOpsTry.branch result
  match outcome with
  | .Continue value => next value t
  | .Break residual =>
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
      (Opening Basis) (core.convert.FromSame ops.Error) residual

theorem step_good {α : Type} {body : Step α} {value : α} {t : rc}
    (call : body = ok (.Ok value,t)) (next : α → rc → Result Reply) :
    step body next = next value t := by
  unfold step
  rw [call,bind_ok]
  change (do
    let branch ← core.result.Result.Insts.CoreOpsTry.branch (.Ok value : core.result.Result _ ops.Error)
    match branch with
    | .Continue value => next value t
    | .Break rest =>
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (Opening Basis) (core.convert.FromSame ops.Error) rest) = _
  simp [core.result.Result.Insts.CoreOpsTry.branch]

theorem step_bad {α : Type} {body : Step α} {error : ops.Error} {t : rc}
    (call : body = ok (.Err error,t)) (next : α → rc → Result Reply) :
    step body next = ok (.Err error) := by
  unfold step
  rw [call,bind_ok]
  change (do
    let branch ← core.result.Result.Insts.CoreOpsTry.branch (.Err error : core.result.Result α ops.Error)
    match branch with
    | .Continue value => next value t
    | .Break rest =>
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (Opening Basis) (core.convert.FromSame ops.Error) rest) = _
  simp [core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual]

def staged [Callbacks] {α : Type} (c : ops.Circuit α) (ctx : α) (tail : Slice U8)
    (iv seed : Digest) : Result Reply := do
  let shape ← c.shape ctx
  let t ← ops.Transcript.new tail iv seed true
  step (ops.Transcript.next_digest t) fun root t₁ => do
    let (z,t₂) ← ops.Transcript.samples t₁ shape.mu
    step (ops.Transcript.next_scalar t₂) fun ood t₃ => do
      let log ← c.log ctx
      step (ops.read_sumcheck t₃ log) fun r t₄ => do
        let count ← c.active ctx
        let weight ← ops.active_weight r.point.deref count
        step (ops.gkr.verify_scaled t₄ r weight) fun opening t₅ =>
          step (ops.packing.verify c t₅ ctx opening) fun packed t₆ =>
            let (point,slices) := packed
            step (c.verify_links ctx t₆) fun linked t₇ =>
              let (linkPoint,linkValue) := linked
              step (ops.packing.verify_points c t₇ ctx linkPoint.deref linkValue) fun claims t₈ => do
                let all ← claims.push (z,ood)
                let ((ring,weight),t₉) ← ops.verifier.ring_switch point slices.deref t₈
                let (a,t₁₀) ← ops.Transcript.sample t₉
                let target ← ops.batch_slice
                  (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
                  a ring all.deref ()
                ok (.Ok ⟨t₁₀,shape,root,target,⟨a,weight,all⟩⟩)

theorem staged_exact [Callbacks] {α : Type} (c : ops.Circuit α) (ctx : α)
    (tail : Slice U8) (iv seed : Digest) :
    reduce_stack c ctx tail iv seed = staged c ctx tail iv seed := by
  unfold reduce_stack staged step
  repeat' first
    | (apply congrArg (Aeneas.Std.bind _); funext event
       try (cases event <;> rfl))
    | (split <;> try rfl)

end
end RustReduceStack
