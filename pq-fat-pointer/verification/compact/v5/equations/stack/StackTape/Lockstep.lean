module
import all TapeBufferReader
public import StackTape.Rounds

/-! The selector loops and constructor meet at equal vectors. The
    shared arithmetic then forces the same branch at every round. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent)
open alloc.vec
set_option maxHeartbeats 1800000
set_option maxRecDepth 2300

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T}
    {verdict : TypedResult} {unread : RustStackIntro.ops.Transcript}

def typedTrace (rho : ops.F192) (xs : List ops.F192) (ms : List Message) :
    RustStackIntro.ops.Transcript :=
  .challenge rho :: (RustStackIntro.challenges xs ++ ms.flatMap Message.events)

theorem lockstep (rho : ops.F192) (xs : List ops.F192) (ms : List Message) (n : Usize)
    (pending : Pending raw last t (trace rho xs ms))
    (size : xs.length = n.val) (count : ms.length = n.val)
    (typedResult : RustStackIntro.read_sumcheck (typedTrace rho xs ms) n = ok (verdict,unread)) :
    read_sumcheck t n ⦃ out => Coupled raw last verdict unread out.1 out.2 ⦄ := by
  obtain ⟨t₁,sampled,post₁⟩ := drawn pending
  let empty := Vec.with_capacity ops.F192 n
  have span : empty.val.length + xs.length = n.val := by
    change 0 + xs.length = n.val
    omega
  obtain ⟨⟨t₂,picked⟩,sel,eq,post₂⟩ := TapeBufferReader.found (selector xs empty n post₁ span)
  obtain ⟨⟨after,other⟩,lsel,residual,same⟩ := TapeBufferReader.found
    (RustStackIntro.selector xs empty n (ms.flatMap Message.events) span)
  have matched : other = picked := Vec.ext _ _ (same.trans eq.symm)
  subst after
  subst other
  obtain ⟨initial,start,_⟩ := TapeBufferReader.found (RustReduction.new_correct rho picked)
  unfold empty at sel lsel
  simp only [RustStackIntro.read_sumcheck,typedTrace,RustStackIntro.ops.Transcript.sample,
    RustGkrLayer.ops.Transcript.sample,uncurry_apply_pair,bind_ok,
    RustStackIntro.converted,lsel,RustStackIntro.ops.Reduction.new,start] at typedResult
  simp only [read_sumcheck,sampled,bind_ok,uncurry_apply_pair,converted,sel,ops.Reduction.new,start]
  exact rounds ms initial n post₂ count typedResult

end RustStackTape
