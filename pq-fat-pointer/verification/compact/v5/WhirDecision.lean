module
import all TapeBufferReader
public import WhirCallbacks

/-! A successful first pass rules out further transcript failures for
    this suffix, provided the prefix has delivered its specified state.
    The two equation guards can still reject. The outer finish callback
    runs on success only, and must return the complete first-pass Read. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge RustNonce
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirHost WhirBatch WhirDispatch
open RustWhirConfig.whir
set_option maxHeartbeats 1800000
set_option maxRecDepth 2200

variable {X : Type} {s : Session X} {p : Input} {held : Held X} {r : Reader X}
  {k : Nat} {seed tail root : Bytes} {first : Log} {b c : Cursor} {es : List Event}

def finish (out : Result (core.result.Result Unit Error × Session X)) :
    Result (core.result.Result Log Error) := do
  let (status,t) ← out
  match status with
  | .Ok _ => transcript.Transcript.finish t.tape
  | .Err why => ok (.Err why)

def suffix (mapError : RustWhirConfig.VerifierError → Error)
    (driver : Reader X) (s : Session X) (mu lanes : Usize) (claim : E) (digest : Root) :
    Result (core.result.Result Log Error) := do
  let out ← derive_config mu 1#usize
  match out with
  | .Err e => ok (.Err (mapError e))
  | .Ok cfg => finish (Run driver s mu lanes claim digest cfg)

inductive Decision (first : Log) :
    core.result.Result Log Error → Option (Unit × List Event) → Prop
  | accept : Decision first (.Ok first) (some ((),[]))
  | query : Decision first (.Err .WhirFinalQuery) none
  | terminal : Decision first (.Err .WhirTerminal) none

theorem agreed_finish {out : Result (core.result.Result Unit Error × Session X)}
    {spec : Option (Unit × List Event)}
    (agree : Agrees (image p held) p.first out spec) :
    finish out ⦃ result => Decision p.first result spec ⦄ := by
  obtain ⟨(_|err),t,rfl,h⟩ := agree
  · obtain ⟨rfl,_,_,_,done⟩ := h
    have exactRead := Progress.finish (p := p) (t := t.tape) done.ready.2.2
    simp only [finish,bind_ok,uncurry_apply_pair,exactRead,spec_ok]
    exact .accept
  · obtain ⟨rfl,bad⟩ := h
    simp only [finish,bind_ok,uncurry_apply_pair,spec_ok]
    rcases bad with ⟨rfl,_⟩ | ⟨rfl,_⟩
    · exact .query
    · exact .terminal

theorem checked (mapError : RustWhirConfig.VerifierError → Error)
    (plan : Prepared k seed tail first p root b c es)
    (mu lanes : Usize) (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (claim : E) (digest : Root) (matchRoot : rootBytes digest = root)
    (active : Active tail s.tape c)
    (empty : point s.folds = []) (fresh : held s.host [])
    (basis : Weight)
    (glue : Glue (driver p held r) (image p held) (shape k) p.first basis) :
    suffix mapError (driver p held r) s mu lanes claim digest ⦃ result =>
      Decision first result ((Algebra.whir (shape k) (scalar claim) basis).run es) ⦄ := by
  obtain ⟨lo,hi⟩ := plan.valid
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  obtain ⟨ans,run,cfg,okCfg,config,_⟩ := TapeBufferReader.found
    (ReaderWhirConfig.derive_signer k lo hi mu hm)
  have tape : Tape (image p held).authorized (levels (shape k)) ((image p held).digest digest) es :=
    by rw [show (image p held).digest digest = root from matchRoot]; exact plan.tape
  have done := plan.ready active
  have start : At (image p held) p.first s [] [] es := ⟨⟨empty,fresh,done⟩,done.seen⟩
  have operations : Equations (driver p held r) (image p held) (shape k) p.first basis :=
    WhirFold.equations k lo hi TranscriptVerifierError.MultilinearSize (read r) (image p held) p.first basis glue
  have agree := WhirHost.equations (reads k lo hi p held r) operations
    ⟨range,width,hm,hw⟩ cfg config claim digest tape start
  rw [←plan.record]
  simp only [suffix,run,okCfg,bind_ok]
  exact agreed_finish agree

end Compact.Portable.WhirFlow
