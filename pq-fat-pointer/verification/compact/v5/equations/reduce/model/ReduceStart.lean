module
public import NativeInitialExit
public import Reduce.Batching

/-!
The standalone reduction wraps the translated transcript functions to
convert errors and move field limbs. Reuse the entire native observation
so that the sumcheck sees exactly the state established by these calls.
-/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open RustReduceStack NativeInitial
set_option maxHeartbeats 1300000
set_option maxRecDepth 2100

variable {k : Nat} {raw : Slice U8} {iv seed : Root}
    {root : Bytes} {earlier es : List Event} {mu : Usize}

theorem samples {t u : rc} {z : alloc.vec.Vec ReaderNonce.E}
    (run : RustNonce.transcript.Transcript.samples t mu = ok (z,u)) :
    ops.Transcript.samples t mu = ok (WhirFlow.vector z,u) := by
  rw [ops.Transcript.samples,run,bind_ok]
  rfl

theorem initial (domain : rootBytes iv = Hash.domain marker)
    (width : mu.val = (shape k).mu)
    (plan : WhirTape.Plan k (rootBytes seed) (bytes raw) root earlier es) :
    ∃ t₀ t₁ t₂ t₃ digest z x b last rest,
      ops.Transcript.new raw iv seed true = ok t₀ ∧
      ops.Transcript.next_digest t₀ = ok (.Ok digest,t₁) ∧
      ops.Transcript.samples t₁ mu = ok (WhirFlow.vector z,t₂) ∧
      ops.Transcript.next_scalar t₂ = ok (.Ok (WhirFlow.element x),t₃) ∧
      Observed k (rootBytes seed) (bytes raw) root earlier digest z x b last rest ∧
      Live (bytes raw) t₃ b ∧ Pending (bytes raw) last t₃ rest := by
  obtain ⟨t₀,t₁,t₂,t₃,digest,z,x,b,last,rest,start,first,drawn,value,seen,live,ready⟩ :=
    NativeInitial.read raw iv seed mu domain width plan
  refine ⟨t₀,t₁,t₂,t₃,digest,z,x,b,last,rest,start,?_,samples drawn,?_,seen,live,ready⟩
  · simp [ops.Transcript.next_digest, lower,first]
  · simp [ops.Transcript.next_scalar,lower,value,decode,WhirFlow.element]

end Compact.Portable.NativeExit.Layout
