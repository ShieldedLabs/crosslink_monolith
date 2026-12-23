module
import all TapeBufferReader
public import Reduce.Connect
public import ReduceFinish
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol ScalarBridge RustPilot
open Compact.Portable Compact.Portable.NativeInitial
open Compact.Portable.NativeExit.Layout
noncomputable section
set_option maxHeartbeats 2000000
set_option maxRecDepth 2600

def toExit : Reply → core.result.Result NativeExit.Stage RustExit.Error
  | .Err _ => .Err ()
  | .Ok o => .Ok ⟨o.transcript,⟨o.shape.mu,o.shape.n_lanes⟩,o.root,o.target,basis_at o.basis⟩

def native (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine) :
    RustExit.Reduce := fun ctx raw iv seed => do
  let o ← @reduce_stack (callbacks cpu) _ (circuit m) (NativeExit.restore ctx) raw iv seed
  ok (toExit o)

def afterWeight [Callbacks] {α : Type} (c : ops.Circuit α) (ctx : α)
    (g : ops.StackShape) (root : Digest) (z : alloc.vec.Vec E) (ood : E)
    (r : ops.Reduction) (t : rc) (w : ops.F) : Result Reply :=
  step (ops.gkr.verify_scaled t r w) fun opening t₅ =>
    step (ops.packing.verify c t₅ ctx opening) fun (point,slices) t₆ =>
      step (c.verify_links ctx t₆) fun (linkPoint,linkValue) t₇ =>
        step (ops.packing.verify_points c t₇ ctx linkPoint.deref linkValue) fun claims t₈ => do
          let all ← claims.push (z,ood)
          let ((ring,weight),u) ← ops.verifier.ring_switch point slices.deref t₈
          let (a,v) ← ops.Transcript.sample u
          let target ← ops.batch_slice
            (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
            a ring all.deref ()
          ok (.Ok ⟨v,g,root,target,⟨a,weight,all⟩⟩)

theorem reductionPrefix (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (finish : ∀ i ctx root earlier es b last digest z x rest,
      NativeInstance.Matches ctx i →
      Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier digest z x b last rest →
      ∀ (g : ops.StackShape) (calls : Usize) (rho : ops.F) xs middle trace tail r t,
      g.mu.val = (shape i.s.signers.card).mu → g.n_lanes.val = (shape i.s.signers.card).lanes →
      calls.val = 561 * i.s.signers.card →
      RustStackTape.Cut (shape i.s.signers.card) b last middle rest trace tail →
      Live (bytes i.tail) t middle →
      RustStackTape.Exit (shape i.s.signers.card) (bytes i.tail) last rest rho xs tail (.Ok r) t →
      spec (do
        let w ← ops.active_weight r.point.deref calls
        @afterWeight (callbacks cpu) _ (circuit m) ctx g digest (WhirFlow.vector z)
          (WhirFlow.element x) (liftReduction r) t w)
        (fun out => NativeExit.Reduction i ctx root earlier es (toExit out))) :
    NativeExit.Reduce (native cpu m) := by
  let _ : Callbacks := callbacks cpu
  intro i _ ctx formed root earlier es plan iv domain
  obtain ⟨g,calls,log,block,groups,high,hg,ha,hl,_,_,_,hc,hlog,_,_,_,hmu,hlanes⟩ :=
    getters_exact formed
  obtain ⟨t₀,t₁,t₂,t₃,digest,z,x,b,last,rest,start,first,drawn,datum,seen,live,_⟩ :=
    initial domain hmu plan
  unfold native
  rw [NativeExit.roundtrip,staged_exact]
  apply spec_bind
  swap
  · intro out h
    rw [spec_ok]
    exact h
  unfold staged
  change spec (Aeneas.Std.bind (shapeOf ctx) _) _
  rw [hg,bind_ok,start,bind_ok,step_good first,drawn,bind_ok]
  simp only [uncurry_apply_pair]
  rw [step_good datum]
  change spec (Aeneas.Std.bind (getters.log ctx) _) _
  rw [hl,bind_ok]
  obtain ⟨⟨decision,t⟩,rd,rho,xs,ms,middle,tail,_,_,cut,answer,matched⟩ :=
    TapeBufferReader.found (RustStackTape.run log hlog seen live)
  cases decision with
  | Err e =>
    have bad : ops.read_sumcheck t₃ log = ok (.Err 1#u8,t) := by
      simp [ops.read_sumcheck,rd]
    rw [step_bad bad,spec_ok]
    apply reject formed seen
    unfold Compact.Portable.NativeExit.Layout.body NativeInitial.remaining
    rw [StateT.run_bind,matched _ _ es]
    rfl
  | Ok r =>
    have good : ops.read_sumcheck t₃ log = ok (.Ok (liftReduction r),t) := by
      simp [ops.read_sumcheck,rd]
    rw [step_good good]
    change spec (Aeneas.Std.bind (getters.active ctx) _) _
    rw [ha,bind_ok]
    exact finish i ctx root earlier es b last digest z x rest formed seen
      g calls rho xs middle _ tail r t hmu hlanes hc cut answer.exact matched

end
end RustReduceStack
