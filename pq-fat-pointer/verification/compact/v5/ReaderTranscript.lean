module
public import ReaderNonceWindow

/-!
Native transcript initialization, counters and exhaustion. The initial
chain is the first XOF half of the ordered IV and public-input digests.
-/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 500000

def initial (g : Shape) (iv seed : Root) (p : Slice U8) : Cursor :=
  TapeOod.initial g (Hash.hash "FS/init" (rootBytes iv ++ rootBytes seed)) (bytes p)

/-- The number of consumed path bytes plus the unread window can only
    decrease. It bounds every later increment of the back counter. -/
def Bounded (t : T) : Prop := t.path_bytes.val + (bytes t.proof).length ≤ Usize.max

def Started (p : Slice U8) (iv seed : Root) (checked : Bool) (t : T) : Prop :=
  t.proof = p ∧ t.checked = checked ∧ t.path_bytes = 0#usize ∧
  t.read.scalars.val = [] ∧ t.read.openings.val = [] ∧ t.sponge.ground = none ∧
  Represents t.sponge.state ⟨Hash.hash "FS/init" (rootBytes iv ++ rootBytes seed),[]⟩

theorem start (p : Slice U8) (iv seed : Root) (checked : Bool) :
    transcript.Transcript.new p iv seed checked ⦃ t => Started p iv seed checked t ⦄ := by
  obtain ⟨z,hashEq,chain,_⟩ := found
    (TapeSponge.init_hash (rootBytes iv) (rootBytes seed) (by simp [rootBytes]) (by simp [rootBytes]))
  obtain ⟨b,buffer,rep⟩ := found (reset z.1)
  rw [chain] at rep
  simp [transcript.Transcript.new,transcript.Sponge.new,compact.verifier_tape_init,init_eq,proof_hash.Transcript.new,
    hashEq,buffer,transcript.Read.Insts.CoreDefaultDefault.default,
    RustNonce.alloc.vec.Vec.Insts.CoreDefaultDefault.default,spec_ok,Started,
    alloc.vec.Vec.new,rep]

theorem initial_window (g : Shape) (p : Slice U8) (iv seed : Root) (checked : Bool) :
    transcript.Transcript.new p iv seed checked ⦃ t =>
      Started p iv seed checked t ∧ Window t (initial g iv seed p) ∧
      TapeSchedule.Ready (frontBytes g) (initial g iv seed p) ∧ Bounded t ⦄ := by
  apply spec_mono (start p iv seed checked)
  intro t h
  refine ⟨h,?_⟩
  obtain ⟨eq,_,zero,_,_,fresh,rep⟩ := h
  refine ⟨⟨?_,rep,?_⟩,TapeSchedule.fresh_ready _ _ _,?_⟩
  · simp [eq,initial,TapeOod.initial]
  · simp [fresh,initial,TapeOod.initial]
  · simp [Bounded,eq,zero,bytes_length]

theorem counters (t : T) :
    transcript.Transcript.impl.checked t = ok t.checked ∧
    transcript.Transcript.impl.path_bytes t = ok t.path_bytes ∧
    transcript.Transcript.scalars_read t ⦃ n => n.val = t.read.scalars.val.length ⦄ := by
  refine ⟨rfl,rfl,?_⟩
  simp [transcript.Transcript.scalars_read,spec_ok]

theorem finish (t : T) :
    transcript.Transcript.finish t =
      ok (if (bytes t.proof).length = 0 then .Ok t.read else .Err .ProofNotConsumed) := by
  simp [transcript.Transcript.finish,core.slice.Slice.is_empty,bytes_length,
    RustNonce.require,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from]
  split <;> simp

theorem finish_window (t : T) (c : Cursor) (w : Window t c) :
    transcript.Transcript.finish t =
      ok (if c.front = [] ∧ c.back = [] then .Ok t.read else .Err .ProofNotConsumed) := by
  rw [finish,w.unread]
  simp
end Compact.Portable.ReaderTranscript
