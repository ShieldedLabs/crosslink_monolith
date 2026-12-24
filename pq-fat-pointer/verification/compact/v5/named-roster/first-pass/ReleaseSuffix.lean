module
public import PublicVerifier
public import RustExit.Funs
public import Legacy.NativeSecond

@[expose] public section
namespace NamedRoster.ReleaseSuffix
open Aeneas Aeneas.Std Result WP RustPilot
open HistoricalProtocol FlatSpec HistoricalProtocol.Algebra
open HistoricalCompact.Portable
open ScalarBridge (scalar)
noncomputable section

abbrev NativeRead := RustNonce.transcript.Read
abbrev Prefix := Solver.Input → List Event → Option ((Scalar × Algebra.Weight) × List Event)

def oldCallbacks : HistoricalExit.Callbacks :=
  NativeExit.callbacks (fun _ _ _ _ => ok (.Err ()))

@[instance_reducible] def callbacks (r : RustExit.Reduce) : RustExit.Callbacks :=
  ⟨r, oldCallbacks.whir⟩

def instanceOf (ctx : RustInstance.Instance) : RustExit.Instance :=
  ⟨ctx.key, ctx.paths, ctx.seed⟩

def oldOpening (o : RustExit.Opening RustExit.typed.Basis) : NativeExit.Stage :=
  ⟨o.transcript, ⟨o.shape.mu, o.shape.n_lanes⟩, o.root, o.target, o.basis⟩

@[instance_reducible] def pass (r : RustExit.Reduce) : RustEquations.SecondPass where
  run ctx tail := @RustExit.v5.read_equations (callbacks r) (instanceOf ctx) tail

def after : core.result.Result (RustExit.Opening RustExit.typed.Basis) RustExit.Error →
    Result (core.result.Result NativeRead Unit)
  | .Err _ => ok (.Err ())
  | .Ok o => NativeExit.check oldCallbacks (oldOpening o)

/-- The release solver calls the same checked WHIR routine after successful
    reduction, with the precise target, basis, rate, and transcript. -/
theorem entry (r : RustExit.Reduce) (ctx : RustInstance.Instance) (tail : Slice U8) :
    (pass r).run ctx tail = (do
      let iv ← RustExit.v5.iv
      let out ← r (instanceOf ctx) tail iv ctx.seed
      after out) := by
  unfold pass
  dsimp only
  unfold RustExit.v5.read_equations RustExit.typed.reduce_stack
  apply congrArg (Aeneas.Std.bind RustExit.v5.iv)
  funext d
  apply congrArg (Aeneas.Std.bind (r (instanceOf ctx) tail d ctx.seed))
  funext result
  cases result with
  | Ok o =>
    rw [after, NativeExit.check, NativeExit.verify, RustExit.v5.RATE]
    simp only [core.result.Result.Insts.CoreOpsTry.branch, bind_ok, oldOpening,
      RustExit.typed.verify_whir]
    apply congrArg (Aeneas.Std.bind _)
    funext pair
    rcases pair with ⟨(a|e),t⟩
    · simp only [uncurry_apply_pair, bind_ok, NativeExit.finish, RustExit.typed.Transcript.finish]
      apply congrArg (Aeneas.Std.bind _)
      funext answer
      cases answer <;> simp only [bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        RustExit.Error.Insts.CoreConvertFromVerifierError.from]
      exact bind_ok () (fun v : RustExit.Error => ok (.Err v : NativeExit.RustResult))
    · simp only [uncurry_apply_pair, bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        RustExit.Error.Insts.CoreConvertFromVerifierError.from]
      exact bind_ok () (fun v : RustExit.Error => ok (.Err v : NativeExit.RustResult))
  | Err e =>
    simp only [after, core.result.Result.Insts.CoreOpsTry.branch, bind_ok,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from]
    cases e
    exact bind_ok () (fun v : RustExit.Error => ok (.Err v : NativeExit.RustResult))

/-- The remaining prefix proof must account for the native reduction
    and its exact opening state. The suffix does its own WHIR checks. -/
def Reduction (r : RustExit.Reduce) (p : Prefix) : Prop :=
  ∀ ctx tail (inv : Tape.Invocation (NativeSolverEntry.ops (pass r)) ctx tail) root earlier events,
    WhirTape.Plan inv.count.val (rootBytes inv.seed) (bytes tail) root earlier events →
    ∀ iv, rootBytes iv = Hash.domain marker →
    r (instanceOf ctx) tail iv ctx.seed ⦃ out =>
      match out with
      | .Err _ => p (Solver.input ctx) (earlier ++ events) = none
      | .Ok o => ∃ basis,
          p (Solver.input ctx) (earlier ++ events) = some ((scalar o.target, basis), events) ∧
          NativeExit.Opening inv.count.val (rootBytes inv.seed) (bytes tail) root earlier (oldOpening o) basis ⦄

def equations (p : Prefix) (input : Solver.Input) (tail : Bytes) : Option FirstPass.Observation := do
  let events ← readFrom input.paths.length input.seed tail
  let ((target, basis), suffix) ← p input events
  if HistoricalCompact.exhausted ((whir (shape input.paths.length) target basis).run suffix) then
    (ReadStore.capture tail events).map FirstPass.record
  else none

private theorem instanceValues {r : RustExit.Reduce} {ctx : RustInstance.Instance} {tail : Slice U8}
    (inv : Tape.Invocation (NativeSolverEntry.ops (pass r)) ctx tail) :
    (Solver.input ctx).paths.length = inv.count.val ∧ (Solver.input ctx).seed = rootBytes inv.seed := by
  have decoded := Instance.decoded inv.raw
  have original : Instance.decode inv.raw = ok (some inv.statement) := inv.decoded
  rw [original, spec_ok] at decoded
  have built := Instance.admitted inv.raw inv.rows inv.hints tail inv.statement decoded.2 inv.admitted
  have formed : Instance.construct inv.statement inv.rows inv.hints = ok (some ctx) := inv.built
  rw [formed, spec_ok] at built
  obtain ⟨v, same, exactCtx⟩ := built
  cases Option.some.inj same
  obtain ⟨_, _, hintsLen, _⟩ := Read.parts_layout inv.admitted
  constructor
  · change (Compact.Portable.PathVector.view _).length = inv.count.val
    rw [exactCtx.paths, Compact.Portable.PathReader.model, List.length_map, List.length_zipIdx,
      PathInput.markedSeats, PathInput.mark_count, inv.counted, hintsLen]
    omega
  · change _ = rootBytes inv.seed
    exact Option.some.inj (exactCtx.seed.symm.trans inv.seeded)

theorem law (r : RustExit.Reduce) (p : Prefix) (reduces : Reduction r p) :
    NativeSolverEntry.SecondLaw (pass r) (equations p) := by
  intro ctx tail inv
  have prior := NativeCaller.walk_checked inv.count inv.seed tail
  obtain ⟨scan, read, eq⟩ := Driver.returns
    (NativeSchedule.replay_exact inv.count inv.seed tail)
  have first : NativeCaller.walk inv.count inv.seed tail = ok (some inv.observed) := inv.walked
  rw [read, spec_ok, eq, first, spec_ok] at prior
  obtain ⟨all, scanOk, stored⟩ := prior
  obtain ⟨root, earlier, events, rfl, plan⟩ := WhirTape.plan scanOk
  change readFrom inv.count.val (rootBytes inv.seed) (bytes tail) =
    some (earlier ++ events) at scanOk
  obtain ⟨counted, seeded⟩ := instanceValues inv
  rw [entry]
  apply spec_bind (NativeExit.iv)
  intro iv identity
  apply spec_bind (reduces ctx tail inv root earlier events plan iv identity)
  intro out reduced
  cases out with
  | Err e =>
    change p (Solver.input ctx) (earlier ++ events) = none at reduced
    simp [after, equations, counted, seeded, scanOk, reduced, spec_ok, NativeSolverEntry.ordinary]
  | Ok o =>
    obtain ⟨basis, computed, opening⟩ := reduced
    have finish := NativeExit.suffix (fun _ _ _ _ => ok (.Err ()))
      inv.count.val (rootBytes inv.seed) (bytes tail) root earlier events inv.observed
      (by rw [bytes_length]; exact tail.length_ineq) plan stored (oldOpening o) basis opening
    have captured : ReadStore.capture (bytes tail) (earlier ++ events) =
        some (ReadStore.view inv.observed) := stored
    rw [after]
    change NativeExit.check oldCallbacks (oldOpening o) = _ at finish
    rw [finish, spec_ok]
    simp only [equations, counted, seeded, scanOk]
    change _ = (p (Solver.input ctx) (earlier ++ events)).bind _
    rw [computed]
    unfold NativeExit.expected
    cases verdict : HistoricalCompact.exhausted
      ((whir (shape inv.count.val) (scalar o.target) basis).run events) <;>
        simp [verdict, NativeSolverEntry.ordinary, oldOpening, captured, FirstPass.view]


theorem verify_for (r : RustExit.Reduce) (p : Prefix) (reduces : Reduction r p)
    (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    @RustEntry.v5.verify_for (pass r) expected pin st packet ⦃ out =>
      out = Driver.verifyFor (NativeSolverEntry.reference (equations p)) 5 1 [1,1,0,0]
        (bytes expected) pin (bytes st) (bytes packet) ⦄ :=
  PublicVerifier.contextual (pass r) (equations p) (law r p reduces) expected pin st packet

end
end NamedRoster.ReleaseSuffix
