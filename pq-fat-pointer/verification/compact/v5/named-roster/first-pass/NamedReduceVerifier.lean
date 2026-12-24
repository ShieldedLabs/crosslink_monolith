module
import all Legacy.TapeBufferReader
public import NamedReduceLink

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
open HistoricalCompact.Portable.LinkTape
noncomputable section
set_option maxHeartbeats 2600000
set_option maxRecDepth 3200


theorem reduces (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine) :
    ReleaseSuffix.Reduction (native cpu m) Prefix.reference := by
  let _ : Callbacks := callbacks cpu
  intro ctx tail inv root earlier es plan iv domain
  obtain ⟨formed,count,seedEq,lower,upper⟩ := invocation inv
  have support : 1 ≤ ctx.paths.val.length ∧ ctx.paths.val.length ≤ 1024 := ⟨lower,upper⟩
  obtain ⟨plans,ordered⟩ := Signer.plans_exist formed (Prefix.packWords (Solver.input ctx).key)
  obtain ⟨g,calls,log,_,_,_,hg,ha,hl,_,_,_,hc,hlog,_,_,_,hm,hw⟩ := getters_exact ctx support
  change WhirTape.Plan inv.count.val (rootBytes inv.seed) (RustPilot.bytes tail) root earlier es at plan
  change rootBytes ctx.seed = rootBytes inv.seed at seedEq
  rw [← count,← seedEq] at plan
  obtain ⟨t₀,t₁,t₂,t₃,digest,z,x,b,last,rest,start,first,drawn,datum,seen,live,_⟩ :=
    initial domain hm plan
  let c : Case ctx (RustPilot.bytes tail) (rootBytes ctx.seed) root earlier :=
    ⟨RustPilot.bytes inv.rows,RustPilot.bytes inv.raw,RustPilot.bytes inv.hints,plans,
      formed,ordered,support,digest,z,x,b,last,rest,seen⟩
  rw [← count,← seedEq]
  change spec (native cpu m (ReleaseSuffix.instanceOf ctx) tail iv ctx.seed)
    (fun out => output c es out)
  unfold native
  change spec (do
    let o ← @reduce_stack (callbacks cpu) _ (circuit m) ctx tail iv ctx.seed
    ok (toExit o)) _
  rw [staged_exact]
  apply spec_bind
  swap
  · intro o proof
    rw [spec_ok]
    exact proof
  unfold staged
  change spec (Aeneas.Std.bind (shapeOf ctx) _) _
  rw [hg,bind_ok,start,bind_ok,step_good first,drawn,bind_ok]
  simp only [uncurry_apply_pair]
  rw [step_good datum]
  change spec (Aeneas.Std.bind (getters.log ctx) _) _
  rw [hl,bind_ok]
  obtain ⟨⟨decision,t⟩,rd,rho,xs,ms,middle,afterStack,_,_,cut,answer,matched⟩ :=
    TapeBufferReader.found (RustStackTape.run log hlog seen live)
  cases decision with
  | Err e =>
    have bad : ops.read_sumcheck t₃ log = ok (.Err 1#u8,t) := by
      simp [ops.read_sumcheck,rd]
    rw [step_bad bad,spec_ok]
    apply reject c
    unfold remaining
    change (body _ _ _ _).run (rest ++ es) = none
    unfold body
    rw [StateT.run_bind,matched _ _ es]
    rfl
  | Ok r =>
    have good : ops.read_sumcheck t₃ log = ok (.Ok (liftReduction r),t) := by
      simp [ops.read_sumcheck,rd]
    rw [step_good good]
    change spec (Aeneas.Std.bind (getters.active ctx) _) _
    rw [ha,bind_ok]
    apply gkrStages cpu m c g calls rho xs middle _ afterStack r t hc cut answer.exact matched
    intro q d suffix o u gkrCut reached compressed
    apply packStages cpu m c g o u gkrCut reached compressed
    intro endCursor p tail point slices next packCut pending packed
    exact linkStages cpu m c g hm hw point slices next packCut pending compressed packed

theorem verify_for (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    @RustEntry.v5.verify_for (ReleaseSuffix.pass (native cpu m)) expected pin statement packet
      ⦃ out =>
        out = Driver.verifyFor (NativeSolverEntry.reference (ReleaseSuffix.equations Prefix.reference))
          5 1 [1,1,0,0] (RustPilot.bytes expected) pin
          (RustPilot.bytes statement) (RustPilot.bytes packet) ⦄ :=
  Prefix.verify_for _ (reduces cpu m) expected pin statement packet

theorem standalone (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (statement packet : Slice U8) :
    @RustEntry.v5.verify (ReleaseSuffix.pass (native cpu m)) statement packet
      ⦃ out =>
        out = Driver.verify (NativeSolverEntry.reference (ReleaseSuffix.equations Prefix.reference))
          5 1 [1,1,0,0] (RustPilot.bytes statement) (RustPilot.bytes packet) ⦄ :=
  PublicVerifier.standalone _ _ (ReleaseSuffix.law _ _ (reduces cpu m)) statement packet

end
end NamedRoster.Reduction
