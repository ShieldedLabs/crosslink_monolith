module
import all TapeBufferReader
public import NativeBatches

/-! Start the second pass on the same bytes and seed as the first pass.
    The accepted structural walk fixes the digest, all OOD samples, the
    recorded scalar and both body boundary cursors. This does not assume
    any of the arithmetic checks will pass. -/
@[expose] public section
namespace Compact.Portable.NativeInitial
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript RustNonce
open ReadStore (view)
set_option maxHeartbeats 1550000
set_option maxRecDepth 2200

def front (root : Bytes) (z : Algebra.Point) (x : Scalar) : List Event :=
  .digest root :: (z.map Event.challenge ++ [.value x])

structure Observed (k : Nat) (seed raw root : Bytes) (earlier : List Event)
    (digest : Root) (z : alloc.vec.Vec E) (x : E) (b last : Cursor) (rest : List Event) : Prop where
  opened : (TapeOod.opening (shape k).mu).run (WhirTape.cursor k seed raw) = some (root,b)
  constraints : (TapeSchedule.body (shape k)).run b = some ((),last)
  order : earlier = last.events.reverse
  digest_eq : rootBytes digest = root
  length : z.val.length = (shape k).mu
  events : b.events.reverse = front root (z.val.map scalar) (scalar x)
  split : earlier = b.events.reverse ++ rest
  flow : ∀ roots, WhirFlow.Flow roots b rest last

variable {k : Nat} {seed iv : Root} {p : Slice U8} {root raw : Bytes} {mu : Usize}
    {earlier es : List Event} {b last : Cursor} {digest : Root} {z : alloc.vec.Vec E}
    {x : E} {rest : List Event} {t : T}

theorem start (k : Nat) (p : Slice U8) (iv seed : Root) (domain : rootBytes iv = Hash.domain marker) :
    transcript.Transcript.new p iv seed true ⦃ t =>
      Live (bytes p) t (WhirTape.cursor k (rootBytes seed) (bytes p)) ⦄ := by
  obtain ⟨t,run,active⟩ := TapeBufferReader.found (WhirFlow.initial (shape k) p iv seed)
  have h := ReaderTranscript.start p iv seed true
  rw [run,spec_ok] at h ⊢
  obtain ⟨_,_,zero,_,empty,_⟩ := h
  rw [ReaderTranscript.initial,domain] at active
  exact ⟨active,by rw [zero]; rfl,by simp [view,empty]⟩

theorem segment (g : Shape) (clean : b.ground = none)
    (run : (TapeSchedule.body g).run b = some ((),last)) :
    ∃ rest, last.events.reverse = b.events.reverse ++ rest ∧
      ∀ roots, WhirFlow.Flow roots b rest last := by
  obtain ⟨⟨rest,flow⟩,_⟩ := body (roots := fun _ => []) g b last clean run
  exact ⟨rest,flow.events,fun roots => (body g b last clean run).emit flow.events⟩

theorem Observed.pending
    (h : Observed k (rootBytes seed) raw root earlier digest z x b last rest)
    (live : Live raw t b) : Pending raw last t rest := ⟨b,live,h.flow⟩

theorem read (p : Slice U8) (iv seed : Root) (mu : Usize)
    (domain : rootBytes iv = Hash.domain marker) (hm : mu.val = (shape k).mu)
    (plan : WhirTape.Plan k (rootBytes seed) (bytes p) root earlier es) :
    ∃ t₀ t₁ t₂ t₃ d z x b last rest,
      transcript.Transcript.new p iv seed true = ok t₀ ∧
      transcript.Transcript.next_digest t₀ = ok (.Ok d,t₁) ∧
      transcript.Transcript.samples t₁ mu = ok (z,t₂) ∧
      transcript.Transcript.next_scalar t₂ = ok (.Ok x,t₃) ∧
      Observed k (rootBytes seed) (bytes p) root earlier d z x b last rest ∧
      Live (bytes p) t₃ b ∧ Pending (bytes p) last t₃ rest := by
  obtain ⟨b,last,opened,bodyRun,order⟩ := plan.before.read
  obtain ⟨xs,y,len,delta⟩ := WhirTape.opening opened
  have traveled := fun roots => WhirFlow.travelOpening (roots := roots) (by rfl) opened
  obtain ⟨rest,split,bodyFlow⟩ := segment _ (traveled (fun _ => [])).2 bodyRun
  obtain ⟨t₀,init,live⟩ := TapeBufferReader.found (start k p iv seed domain)
  have pending : Pending (bytes p) b t₀ (front root xs y) :=
    ⟨_,live,fun roots => (traveled roots).emit delta⟩
  obtain ⟨d,t₁,step₁,agree₁,next₁⟩ := Pending.digest pending
  obtain ⟨z,t₂,step₂,agree₂,count,next₂⟩ := next₁.samples (len.trans hm.symm)
  obtain ⟨x,t₃,step₃,agree₃,next₃⟩ := Pending.value next₂
  have state := next₃.done
  have events : b.events.reverse = front root (z.val.map scalar) (scalar x) := by
    rw [agree₂,agree₃]
    exact delta
  have observed : Observed k (rootBytes seed) (bytes p) root earlier d z x b last rest :=
    ⟨opened,bodyRun,order,agree₁,count.trans hm,events,order.trans split,bodyFlow⟩
  exact ⟨t₀,t₁,t₂,t₃,d,z,x,b,last,rest,init,step₁,step₂,step₃,observed,state,observed.pending state⟩

end Compact.Portable.NativeInitial
