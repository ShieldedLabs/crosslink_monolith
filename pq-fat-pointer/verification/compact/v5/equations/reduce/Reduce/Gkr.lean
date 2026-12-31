module
import all TapeBufferReader
public import Reduce.Prefix
public import Pack.Plan
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol ScalarBridge RustPilot
open Compact.Portable Compact.Portable.NativeInitial
open Compact.Portable.NativeExit.Layout
noncomputable section
set_option maxHeartbeats 2000000
set_option maxRecDepth 2600

def afterGkr [Callbacks] {α : Type} (c : ops.Circuit α) (ctx : α)
    (g : ops.StackShape) (root : Digest) (z : alloc.vec.Vec E) (ood : E)
    (o : ops.BlakeOpening) (t : rc) : Result Reply :=
  step (ops.packing.verify c t ctx o) fun (point,slices) t₆ =>
    step (c.verify_links ctx t₆) fun (linkPoint,linkValue) t₇ =>
      step (ops.packing.verify_points c t₇ ctx linkPoint.deref linkValue) fun claims t₈ => do
        let all ← claims.push (z,ood)
        let ((ring,weight),u) ← ops.verifier.ring_switch point slices.deref t₈
        let (a,v) ← ops.Transcript.sample u
        let target ← ops.batch_slice
          (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
          a ring all.deref ()
        ok (.Ok ⟨v,g,root,target,⟨a,weight,all⟩⟩)

theorem afterWeight_eq [Callbacks] {α : Type} (c : ops.Circuit α) (ctx : α)
    {g : ops.StackShape} {root : Digest} {z : alloc.vec.Vec E} {ood : E}
    {r : ops.Reduction} {t : rc} {w : ops.F} :
    afterWeight c ctx g root z ood r t w =
      step (ops.gkr.verify_scaled t r w) (afterGkr c ctx g root z ood) := rfl

variable {i : Input} {ctx : RustInstance.Instance} {root : Bytes}
    {earlier es rest : List Event} {b last : Cursor} {digest : Root}
    {z : alloc.vec.Vec ReaderNonce.E} {x : ReaderNonce.E}

theorem afterActive (r : RustReduction.Reduction) (calls : Usize)
    (width : r.point.val.length = (shape i.s.signers.card).logCalls)
    (count : calls.val = 561 * i.s.signers.card) :
    ∃ w, ops.active_weight r.point.deref calls = ok w ∧
      RustReduction.value w =
        RustGkrTape.weight (561 * i.s.signers.card) (r.point.val.map RustReduction.value) := by
  let p : Slice RustActive.field.gf2_64x3.F192 := Slice.from
    (r.point.deref.val.map (fun x => RustActive.ofE (RustWide.toE x))) (by simp)
  have len : p.val.length = (shape i.s.signers.card).logCalls := by
    simp [p,alloc.vec.Vec.deref,width]
  have supported := supported i
  have sz := (bounds supported).callLog
  have plat : 32 ≤ System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have fits : calls.val ≤ 2 ^ p.val.length := by
    rw [len,count]
    have nz : 561 * i.s.signers.card - 1 ≠ 0 := by omega
    have h : (561 * i.s.signers.card - 1).log2 < (shape i.s.signers.card).logCalls :=
      Nat.lt_of_succ_le (Nat.le_max_right _ _)
    have bound := (Nat.log2_lt nz).mp h
    omega
  obtain ⟨w,h,hw⟩ := RustActive.active_correct p calls (by omega) fits
  refine ⟨RustWide.ofE (RustActive.toE w),?_,?_⟩
  · unfold ops.active_weight
    change (Aeneas.Std.bind (RustActive.active_weight p calls) _) = _
    rw [h,bind_ok]
  · have vals : p.val.map (scalar ∘ RustActive.toE) = r.point.val.map RustReduction.value := by
      simp only [p,Slice.from_val,alloc.vec.Vec.deref,List.map_map,Function.comp_def]
      rfl
    unfold RustGkrTape.weight
    rw [← count,← vals,← hw]
    rfl

theorem gkrStages (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier digest z x b last rest)
    (g : ops.StackShape) (calls : Usize) (rho : ops.F) xs middle trace tail r t
    (hc : calls.val = 561 * i.s.signers.card)
    (cut : RustStackTape.Cut (shape i.s.signers.card) b last middle rest trace tail)
    (live : Live (bytes i.tail) t middle)
    (accepted : RustStackTape.Exit (shape i.s.signers.card) (bytes i.tail) last rest rho xs tail (.Ok r) t)
    (finish : ∀ q d suffix o u,
      RustGkrTape.Cut (shape i.s.signers.card) middle last d tail q suffix →
      Live (bytes i.tail) u d →
      (Algebra.compression (PathLink.tables (PathVector.view ctx.paths)) (shape i.s.signers.card)
        (561 * i.s.signers.card)).run (rest ++ es) =
        some ((o.point.val.map scalar,o.slices.val.map scalar),suffix ++ es) →
      spec (@afterGkr (callbacks cpu) _ (circuit m) ctx g digest (WhirFlow.vector z)
        (WhirFlow.element x) (shortOpening o) u)
        (fun out => NativeExit.Reduction i ctx root earlier es (toExit out))) :
    spec (do
      let w ← ops.active_weight r.point.deref calls
      @afterWeight (callbacks cpu) _ (circuit m) ctx g digest (WhirFlow.vector z)
        (WhirFlow.element x) (liftReduction r) t w)
      (fun out => NativeExit.Reduction i ctx root earlier es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨w,weight,hw⟩ := afterActive r calls accepted.2.1 hc
  rw [weight,bind_ok,afterWeight_eq]
  have bounds := supported i
  obtain ⟨⟨verdict,u⟩,run,q,d,suffix,split,answer,result⟩ :=
    TapeBufferReader.found (RustGkrControl.Machine.run cpu w bounds.1 bounds.2 cut live accepted hw)
  have gates (runEvents : List Event) :
      (Algebra.compression (PathLink.tables (PathVector.view ctx.paths)) (shape i.s.signers.card)
        (561 * i.s.signers.card)).run runEvents =
      (Algebra.compression Algebra.tables (shape i.s.signers.card)
        (561 * i.s.signers.card)).run runEvents := by
    unfold Algebra.compression
    rfl
  cases verdict with
  | Err e =>
    have bad : ops.gkr.verify_scaled t (liftReduction r) w = ok (.Err 1#u8,u) := by
      change mapResult shortOpening (RustGkrControl.Machine.verify cpu t r w) = _
      simp [mapResult,run]
    rw [step_bad bad,spec_ok]
    apply reject formed seen
    unfold Compact.Portable.NativeExit.Layout.body NativeInitial.remaining
    rw [StateT.run_bind,gates,result.2 es]
    rfl
  | Ok o =>
    have good : ops.gkr.verify_scaled t (liftReduction r) w = ok (.Ok (shortOpening o),u) := by
      change mapResult shortOpening (RustGkrControl.Machine.verify cpu t r w) = _
      simp [mapResult,run]
    rw [step_good good]
    have reached : Live (bytes i.tail) u d := by
      unfold RustGkrControl.Answer at answer
      split at answer
      · exact answer.1
      · cases answer.1
    exact finish q d suffix o u split reached ((gates _).trans (result.2 es))

end
end RustReduceStack
