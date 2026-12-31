module
import all TapeBufferReader
public import NativeDispatch
public import NativePrepared

/-! A checked opening suffices for the remainder of the second pass.
    The selected branch verifies the actual WHIR claims and consumes the
    transcript. A successful second pass returns the complete original
    Read. Only the pre-WHIR reduction law remains as a premise. -/
@[expose] public section
namespace Compact.Portable.NativeExit
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol FlatContract
set_option maxHeartbeats 1700000
set_option maxRecDepth 2500

theorem suffix (r : RustExit.Reduce) : Suffix (callbacks r) := by
  intro k seed raw root earlier es first limit plan kept o basis opened
  obtain ⟨p,a,c,prepared,okT⟩ := prepare limit plan kept opened
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k plan.valid.1 plan.valid.2
  obtain ⟨_,cfgEq,cfg,rfl,config,_⟩ := TapeBufferReader.found
    (ReaderWhirConfig.derive_signer k plan.valid.1 plan.valid.2 o.shape.mu opened.mu)
  have agreement := WhirGlue.execute prepared o.shape.mu o.shape.n_lanes opened.mu opened.lanes
    o.target o.root opened.digest okT o.basis basis opened.applies cfg config
  obtain ⟨answer,u,ran,verdict⟩ := agreement
  have actual : verify (callbacks r) o = ok (answer,u.tape) :=
    dispatch opened.checked (by rw [opened.mu]; exact range.1) (by rw [opened.lanes]; exact width)
      cfgEq ran
  cases answer with
  | Err e =>
    obtain ⟨bad,_⟩ := verdict
    rw [reject _ o u.tape e actual,bad]
    rfl
  | Ok unitResult =>
    cases unitResult
    obtain ⟨yes,_,_,_,done⟩ := verdict
    have finished := WhirFlow.Progress.finish (p := p) (t := u.tape) done.ready.2.2
    rw [prepared.record] at finished
    simp only [check,actual,bind_ok,uncurry_apply_pair,finish,finished,yes,expected,Compact.exhausted,ite_true]

theorem law (r : RustExit.Reduce) (proof : Reduce r) :
    NativeReached.Law (pass (callbacks r)) :=
  reached _ proof (suffix r)

theorem standalone (r : RustExit.Reduce) (proof : Reduce r) (st packet : Slice U8) :
    NativeEntry.verify (pass (callbacks r)) st packet ⦃ result =>
      result = Compact.verify FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ :=
  NativeReached.standalone _ (law r proof) st packet

theorem accepts (r : RustExit.Reduce) (proof : Reduce r) (st packet : Slice U8) :
    NativeEntry.verify (pass (callbacks r)) st packet ⦃ result =>
      result = true ↔ Accepts candidate FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ :=
  NativeReached.accepts _ (law r proof) st packet

theorem delivered (r : RustExit.Reduce) (proof : Reduce r) (supplied : Slice U8)
    (pin : Bool) (st packet : Slice U8) :
    NativeEntry.verifyFor (pass (callbacks r)) supplied pin st packet ⦃ result =>
      result = true ↔ CallerCheck.Intended (bytes supplied) pin FlatProtocol.cfg
        ⟨bytes st,bytes packet⟩ ⦄ :=
  NativeReached.delivered _ (law r proof) supplied pin st packet

end Compact.Portable.NativeExit
