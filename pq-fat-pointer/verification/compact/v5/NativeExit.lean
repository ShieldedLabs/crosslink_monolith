module
import all TapeBufferReader
public import NativeReached
public import NativeReduce
public import RustExit.Funs

/-!
Exact short-circuiting of v5::read_equations on the projected application
types. The callback parameters cover the reduction and WHIR only. Both
the protocol IV and the final transcript consumption check are concrete.
-/
@[expose] public section
namespace Compact.Portable.NativeExit
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
set_option maxHeartbeats 1100000

abbrev T := RustExit.typed.Transcript
abbrev Log := RustExit.typed.Read
abbrev Error := RustExit.typed.VerifierError
abbrev Basis := RustExit.typed.Basis
abbrev Stage := RustExit.Opening Basis
abbrev RustResult := core.result.Result Log RustExit.Error

def instanceOf (ctx : RustInstance.Instance) : RustExit.Instance :=
  ⟨ctx.key,ctx.paths,ctx.seed⟩

def restore (ctx : RustExit.Instance) : RustInstance.Instance :=
  ⟨ctx.key,ctx.paths,ctx.seed⟩

theorem roundtrip (ctx : RustInstance.Instance) : restore (instanceOf ctx) = ctx := rfl

@[instance_reducible] def pass (f : RustExit.Callbacks) : RustEquations.SecondPass where
  run ctx tail := @RustExit.v5.read_equations f (instanceOf ctx) tail

def verify (f : RustExit.Callbacks) (o : Stage) :=
  f.whir o.transcript o.shape.mu o.shape.n_lanes 1#usize o.target o.root o.basis

def finish (t : T) : Result RustResult := do
  let out ← RustNonce.transcript.Transcript.finish t
  match out with
  | .Ok read => ok (.Ok read)
  | .Err _ => ok (.Err ())

def check (f : RustExit.Callbacks) (o : Stage) : Result RustResult := do
  let (ans,t) ← verify f o
  match ans with
  | .Ok _ => finish t
  | .Err _ => ok (.Err ())

def after (f : RustExit.Callbacks) : core.result.Result Stage RustExit.Error → Result RustResult
  | .Ok o => check f o
  | .Err _ => ok (.Err ())

theorem iv : RustExit.v5.iv ⦃ d => rootBytes d = Hash.domain marker ⦄ := by
  unfold RustExit.v5.iv
  apply spec_bind TapeSponge.v5_iv
  intro d hd
  exact (spec_ok _).mpr hd

/-- The rate, original suffix, IV, seed, target and basis are precisely
    those used in the generated Rust caller. All effects are retained. -/
theorem entry (f : RustExit.Callbacks) (ctx : RustInstance.Instance) (tail : Slice U8) :
    (pass f).run ctx tail = (do
      let d ← RustExit.v5.iv
      let out ← f.reduce (instanceOf ctx) tail d ctx.seed
      after f out) := by
  unfold pass
  dsimp only
  unfold RustExit.v5.read_equations RustExit.typed.reduce_stack
  apply congrArg (Aeneas.Std.bind RustExit.v5.iv)
  funext d
  apply congrArg (Aeneas.Std.bind (f.reduce (instanceOf ctx) tail d ctx.seed))
  funext result
  cases result with
  | Ok o =>
    rw [after,check,verify,RustExit.v5.RATE]
    simp only [core.result.Result.Insts.CoreOpsTry.branch,bind_ok,RustExit.typed.verify_whir]
    apply congrArg (Aeneas.Std.bind _)
    funext pair
    rcases pair with ⟨(a|e),t⟩
    · simp only [uncurry_apply_pair,bind_ok,finish,
        RustExit.typed.Transcript.finish]
      apply congrArg (Aeneas.Std.bind _)
      funext answer
      cases answer <;> simp only [bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        RustExit.Error.Insts.CoreConvertFromVerifierError.from]
      exact bind_ok () (fun v : RustExit.Error => ok (.Err v : RustResult))
    · simp only [uncurry_apply_pair,bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        RustExit.Error.Insts.CoreConvertFromVerifierError.from]
      exact bind_ok () (fun v : RustExit.Error => ok (.Err v : RustResult))
  | Err e =>
    simp only [after,core.result.Result.Insts.CoreOpsTry.branch,bind_ok,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from]
    cases e
    exact bind_ok () (fun v : RustExit.Error => ok (.Err v : RustResult))

theorem finish_exact (t : T) :
    finish t = ok (if (bytes t.proof).length = 0 then .Ok t.read else .Err ()) := by
  rw [finish,ReaderTranscript.finish]
  split <;> simp only [bind_ok]

theorem reject (f : RustExit.Callbacks) (o : Stage) (t : T) (e : Error)
    (bad : verify f o = ok (.Err e,t)) : check f o = ok (.Err ()) := by
  simp only [check,bad,bind_ok,uncurry_apply_pair]

theorem complete (f : RustExit.Callbacks) (o : Stage) (t : T)
    (done : verify f o = ok (.Ok (),t)) :
    check f o = ok (if (bytes t.proof).length = 0 then .Ok t.read else .Err ()) := by
  rw [check,done,bind_ok,uncurry_apply_pair]
  exact finish_exact t

end Compact.Portable.NativeExit
