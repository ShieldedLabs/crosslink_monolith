module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import ReducePoints

/-!
The physical end of the standalone reduction. The first sixteen remaining
challenges feed the ring map. The seventeenth batches that target with
the in-order link claims and the appended out-of-domain value. The callable
basis is checked at every query of the supported width.
-/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open RustReduceStack NativeInitial ScalarBridge alloc.vec
set_option maxHeartbeats 1700000
set_option maxRecDepth 2300

variable {g : Shape} {raw : Bytes} {last : Cursor} {random : Algebra.Point} {alpha : Scalar}

/-- Exactly the result of the algebraic tail of NativeInitial.remaining. -/
def outcome (p s : Vec E) (claims : Vec Claim) (z : Vec E) (x : E)
    (random : Algebra.Point) (alpha : Scalar) :=
  Algebra.ring (pointView p) (pointView s) random alpha
    (claimsView claims.val ++ [(pointView z,scalar x)])

theorem tail_calls [Callbacks] {α : Type} (c : ops.Circuit α)
    (p s : Vec E) (claims : Vec Claim) (t : rc) (z : Vec E) (x : E)
    (b : Bounds g) (opened : p.val.length = g.mu) (size : z.val.length = g.mu)
    (dims : (claimsView claims.val).length = g.groups ∧
      ∀ x ∈ claimsView claims.val, x.1.length = g.mu)
    (length : random.length = 16)
    (pending : Pending raw last t (random.map Event.challenge ++ [.challenge alpha])) :
    ∃ all first weight u a v target,
      claims.push (z,x) = ok all ∧
      ops.verifier.ring_switch p s.deref t = ok ((first,weight),u) ∧
      ops.Transcript.sample u = ok (a,v) ∧
      ops.batch_slice
        (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
        a first all.deref () = ok target ∧
      all.val = claims.val ++ [(z,x)] ∧
      scalar a = alpha ∧
      scalar target = (outcome p s claims z x random alpha).1 ∧
      Applies (basis_at ⟨a,weight,all⟩) g.mu (outcome p s claims z x random alpha).2 ∧
      Pending raw last v [] := by
  obtain ⟨all,push,exactList,seen,widths⟩ := TapeBufferReader.found
    (append_ood b claims z x size dims)
  obtain ⟨drawn,u,hd,words,number,more⟩ :=
    pending.samples (n := 16#usize) length
  obtain ⟨y,v,ha,lastWord,done⟩ := more.sample
  let a := WhirFlow.element y
  let randomWords := WhirFlow.vector drawn
  have count : randomWords.deref.val.length = 16 := by
    simpa [randomWords,WhirFlow.vector,Vec.deref] using number
  have r : randomWords.deref.val.map scalar = random := by
    simpa [WhirBatch.point,randomWords,Vec.deref] using (WhirFlow.vector_agreement drawn).trans words
  have alphaEq : scalar a = alpha := (WhirFlow.agreement y).trans lastWord
  obtain ⟨⟨first,weight⟩,host,_⟩ := TapeBufferReader.found (ring_open p s.deref randomWords.deref count)
  obtain ⟨target,dispatch,_⟩ := TapeBufferReader.found (target_batch c a first all)
  have law := combine c p s.deref randomWords.deref a all g.mu count opened widths
  have sv : s.deref.val.map scalar = pointView s := by simp [Vec.deref,pointView]
  simp only [host,bind_ok,dispatch,spec_ok,sv,r,alphaEq,seen] at law
  refine ⟨all,first,weight,u,a,v,target,push,?_,?_,dispatch,exactList,alphaEq,law.1,law.2,done⟩
  · dsimp only [randomWords] at host
    simp [ops.verifier.ring_switch,samples hd,host]
  · rw [ops.Transcript.sample,ha,bind_ok]
    rfl

end Compact.Portable.NativeExit.Layout
