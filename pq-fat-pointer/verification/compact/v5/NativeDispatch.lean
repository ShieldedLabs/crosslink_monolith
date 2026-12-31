module
import all TapeBufferReader
public import RustDispatch.Funs

/-!
Source correspondence on the checked standalone WHIR branch. Both the
early row error and the terminal error leave their own transcript state.
The other native modes and the unchecked reader are outside this model.
-/
@[expose] public section
namespace Compact.Portable.NativeExit
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustDispatch RustWhirConfig.whir
set_option maxHeartbeats 1600000
set_option maxRecDepth 2400
noncomputable section

def verifyWhir : RustExit.VerifyWhir := whir.verify_whir

@[instance_reducible] def callbacks (r : RustExit.Reduce) : RustExit.Callbacks :=
  ⟨r,verifyWhir⟩

theorem config (mu : Usize) (cfg : WhirConfig)
    (derived : derive_config mu 1#usize = ok (.Ok cfg)) :
    typed.derive_config mu 1#usize = ok (.Ok (RustDispatch.cast cfg)) := by
  rw [typed.derive_config,derived,bind_ok]

private theorem shift : 1#usize <<< whir.INITIAL_FOLDING_FACTOR = ok 64#usize := by
  have small : (6#usize).val < System.Platform.numBits := by
    cases System.Platform.numBits_eq <;> scalar_tac
  obtain ⟨x,h,hx⟩ := TapeBufferReader.found (Usize.ShiftLeft_spec 1#usize 6#usize small)
  rw [whir.INITIAL_FOLDING_FACTOR,h]
  apply congrArg ok
  apply UScalar.eq_of_val_eq
  rw [hx.1]
  change 64 % Usize.size = 64
  exact Nat.mod_eq_of_lt (by scalar_tac)

variable {mu lanes : Usize} {t : T} {o : E} {root : Root} {b : Basis} {cfg : WhirConfig}
  {answer : core.result.Result Unit Error} {u : WhirGlue.State}

def start (t : T) (b : Basis) : whir.checked_host.Host :=
  ⟨t,b,Vec.new E,Vec.new WhirGlue.Claim⟩

theorem enter (run : Run (WhirGlue.driver b) (WhirGlue.fresh t) mu lanes o root cfg =
    ok (answer,u)) :
    whir.checked.run (start t b) mu lanes o root cfg.folds.deref cfg.log_inv_rates.deref
      cfg.queries = ok (answer,⟨u.tape,b,u.folds,u.host⟩,id) := by
  unfold Run WhirGlue.fresh at run
  simp only [whir.checked.run,start,run,bind_ok,uncurry_apply_pair]

theorem dispatch (checked : t.checked = true)
    (range : 18 ≤ mu.val) (width : 1 ≤ lanes.val ∧ lanes.val ≤ 64)
    (derived : derive_config mu 1#usize = ok (.Ok cfg))
    (run : Run (WhirGlue.driver b) (WhirGlue.fresh t) mu lanes o root cfg = ok (answer,u)) :
    verifyWhir t mu lanes 1#usize o root b = ok (answer,u.tape) := by
  have lo : lanes > 0#usize := by scalar_tac
  have hi : lanes ≤ 64#usize := by scalar_tac
  have large : mu ≥ 18#usize := by scalar_tac
  have joined := enter run
  unfold start at joined
  simp only [verifyWhir,whir.verify_whir,whir.walk_whir,config mu cfg derived,
    core.result.Result.Insts.CoreOpsTry.branch,bind_ok,ite_eq_left lo,shift,hi,decide_true,
    typed.VerifierError.WhirShape,typed.require,RustNonce.require,typed.Transcript.checked,
    RustNonce.transcript.Transcript.impl.checked,checked,eq_self,massert_True,large,
    RustDispatch.cast,joined,uncurry_apply_pair]
  cases answer <;> simp [core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from,core.result.Result.map,
    P.Insts.CoreOpsFunctionFnOnceTupleTTuple.call_once,core.mem.drop,bind_ok]

end
end Compact.Portable.NativeExit
