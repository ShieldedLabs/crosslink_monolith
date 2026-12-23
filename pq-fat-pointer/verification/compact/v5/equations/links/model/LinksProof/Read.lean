module
public import LinksProof.Control
public import Points.Weights
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round dot fold mle atIndex)
open Compact.Portable Compact.Portable.NativeInitial
open RustPackDot (value)
noncomputable section

theorem readValues (n : Usize) {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {xs : Point} {tail : List Event} (count : xs.length = n.val)
    (pending : Pending raw last t (xs.map Event.value ++ tail)) :
    ∃ ys u, ops.Transcript.next_scalars t n = ok (.Ok ys,u) ∧ ys.val.map wordValue = xs ∧
      Pending raw last u tail :=
  RustPackTape.readValues n count pending

theorem readSamples (n : Usize) {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {xs : Point} {tail : List Event} (count : xs.length = n.val)
    (pending : Pending raw last t (xs.map Event.challenge ++ tail)) :
    ∃ ys u, ops.samples t n = ok (ys,u) ∧ ys.val.map value = xs ∧ Pending raw last u tail :=
  RustPackTape.readSamples n count pending

theorem eqValue {α : Type} (evaluator : Eval α) (q : Slice F) (xs : Slice ops.E)
    (qlen : q.val.length = 5) (xlen : xs.val.length = 32) :
    spec (do
      let weights ← ops.eq_table_checked q
      ops.packed_dot (verify_dot.closure_1.Insts.CoreOpsFunctionFnTupleShared0EF192 evaluator)
        weights.deref xs ()) fun out => value out = mle (xs.val.map wordValue) (q.val.map value) := by
  apply spec_bind (RustEqChecked.valuesChecked q (by
    rw [qlen]
    exact lt_of_lt_of_le (by decide) System.Platform.le_numBits))
  intro weights h
  have weightView : weights.deref.val = weights.val := by simp [alloc.vec.Vec.deref]
  change weights.val.map value = (List.range (2^q.val.length)).map (atIndex (q.val.map value)) at h
  apply spec_mono (dotOut evaluator weights.deref xs)
  intro out r
  rw [r,weightView,h,RustPackPoints.dot_comm,RustPackTape.dot_mle]
  · simp [xlen,qlen]
  · intro x hx
    have hx' : x ∈ weights.val.map value := by rw [h]; exact hx
    obtain ⟨y,_,rfl⟩ := List.mem_map.mp hx'
    exact ScalarBridge.scalar_lt _
  · intro y hy
    obtain ⟨x,_,rfl⟩ := List.mem_map.mp hy
    exact ScalarBridge.scalar_lt _

def linkedPoint (small p : Point) : Point := small ++ [0,0,0] ++ p

theorem extendPoint (small : V) (p : Slice F) (room : small.val.length + 3 + p.val.length ≤ Usize.max) :
    spec (do
      let zero ← ops.F192.ZERO
      let padded ← alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone small (Array.repeat 3#usize zero).to_slice
      alloc.vec.Vec.extend_from_slice ops.F192.Insts.CoreCloneClone padded p) fun out =>
        out.val.map value = linkedPoint (small.val.map value) (p.val.map value) := by
  unfold ops.F192.ZERO RustReduction.ops.F192.ZERO
  rw [bind_ok]
  let empty : F := ⟨0#u64,0#u64,0#u64⟩
  let fill := (Array.repeat 3#usize empty).to_slice
  have bytes : fill.val = [empty,empty,empty] := by simp [fill,Array.to_slice,Array.repeat,Array.from_val]
  apply spec_bind (RustCoefficientInput.extend_exact small fill (by rw [bytes]; simpa using Nat.le_trans (Nat.le_add_right _ _) room))
  intro first hf
  apply spec_mono (RustCoefficientInput.extend_exact first p (by simpa [hf,bytes] using room))
  intro out h
  simp only [h,hf,bytes,linkedPoint,List.map_append,List.map_cons,List.map_nil]
  simp [empty, RustPackDot.value, RustWide.toE, ScalarBridge.scalar]

end
end RustLinksTape
