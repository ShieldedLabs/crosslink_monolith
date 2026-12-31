module
import all Legacy.TapeBufferReader
public import NamedReduceControl

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
noncomputable section
set_option maxHeartbeats 2600000
set_option maxRecDepth 3200

variable {ctx : RustInstance.Instance} {raw seed root : Bytes} {earlier es : List Event}
local notation "sizeOf" => ctx.paths.val.length
local notation "geometryOf" => shape ctx.paths.val.length

theorem afterActive {k : Nat} (supported : 1 ≤ k ∧ k ≤ 1024) (r : RustReduction.Reduction) (calls : Usize)
    (width : r.point.val.length = (shape k).logCalls)
    (count : calls.val = 561 * k) :
    ∃ w, ops.active_weight r.point.deref calls = ok w ∧
      RustReduction.value w =
        RustGkrTape.weight (561 * k) (r.point.val.map RustReduction.value) := by
  let p : Slice RustActive.field.gf2_64x3.F192 := Slice.from
    (r.point.deref.val.map (fun x => RustActive.ofE (RustWide.toE x))) (by simp)
  have len : p.val.length = (shape k).logCalls := by
    simp [p,alloc.vec.Vec.deref,width]
  have sz := (bounds supported).callLog
  have plat : 32 ≤ System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have fits : calls.val ≤ 2 ^ p.val.length := by
    rw [len,count]
    have nz : 561 * k - 1 ≠ 0 := by omega
    have h : (561 * k - 1).log2 < (shape k).logCalls :=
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
    (c : Case ctx raw seed root earlier)
    (g : ops.StackShape) (calls : Usize) (rho : ops.F) xs middle trace tail r t
    (hc : calls.val = 561 * sizeOf)
    (cut : RustStackTape.Cut geometryOf c.b c.last middle c.rest trace tail)
    (live : Live (raw) t middle)
    (accepted : RustStackTape.Exit geometryOf (raw) c.last c.rest rho xs tail (.Ok r) t)
    (finish : ∀ q d suffix o u,
      RustGkrTape.Cut geometryOf middle c.last d tail q suffix →
      Live (raw) u d →
      (Algebra.compression (Algebra.tables) geometryOf
        (561 * sizeOf)).run (c.rest ++ es) =
        some ((o.point.val.map scalar,o.slices.val.map scalar),suffix ++ es) →
      spec (@afterGkr (callbacks cpu) _ (circuit m) ctx g c.digest (WhirFlow.vector c.z)
        (WhirFlow.element c.x) (shortOpening o) u)
        (fun out => output c es (toExit out))) :
    spec (do
      let w ← ops.active_weight r.point.deref calls
      @afterWeight (callbacks cpu) _ (circuit m) ctx g c.digest (WhirFlow.vector c.z)
        (WhirFlow.element c.x) (liftReduction r) t w)
      (fun out => output c es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨w,weight,hw⟩ := afterActive c.supported r calls accepted.2.1 hc
  rw [weight,bind_ok,afterWeight_eq]
  have bounds := c.supported
  obtain ⟨⟨verdict,u⟩,run,q,d,suffix,split,answer,result⟩ :=
    TapeBufferReader.found (RustGkrControl.Machine.run cpu w bounds.1 bounds.2 cut live accepted hw)
  cases verdict with
  | Err e =>
    have bad : ops.gkr.verify_scaled t (liftReduction r) w = ok (.Err 1#u8,u) := by
      change mapResult shortOpening (RustGkrControl.Machine.verify cpu t r w) = _
      simp [mapResult,run]
    rw [step_bad bad,spec_ok]
    apply reject c
    unfold remaining body
    rw [StateT.run_bind,result.2 es]
    rfl
  | Ok o =>
    have good : ops.gkr.verify_scaled t (liftReduction r) w = ok (.Ok (shortOpening o),u) := by
      change mapResult shortOpening (RustGkrControl.Machine.verify cpu t r w) = _
      simp [mapResult,run]
    rw [step_good good]
    have reached : Live (raw) u d := by
      unfold RustGkrControl.Answer at answer
      split at answer
      · exact answer.1
      · cases answer.1
    exact finish q d suffix o u split reached (result.2 es)

end
end NamedRoster.Reduction
