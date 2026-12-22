module
import all TapeBufferReader
public import VerifyTape.Reference
@[expose] public section
namespace RustPackTape
open Aeneas Aeneas.Std WP Result
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round fold)
open Compact.Portable Compact.Portable.NativeInitial Compact.Portable.PackTape
open RustPackDot (value)
noncomputable section

def vectorView (p : alloc.vec.Vec ops.E) : Point := p.val.map wordValue

theorem asVec_view {α β γ : Type} (f : α → β) (g : β → γ) (xs : alloc.vec.Vec α) :
    (asVec f xs).val.map g = xs.val.map (g ∘ f) := by
  simp only [asVec,alloc.vec.Vec.from_val,List.map_map]

theorem native_value (x : RustNonce.field.E) : wordValue (fromNative x) = ReaderNonce.scalar x := by
  change ScalarBridge.scalar (WhirFlow.element x) = ReaderNonce.scalar x
  exact WhirFlow.agreement x

theorem readSamples (n : Usize) {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {xs : Point} {tail : List Event} (count : xs.length = n.val)
    (pending : Pending raw last t (xs.map Event.challenge ++ tail)) :
    ∃ ys u, ops.samples t n = ok (ys,u) ∧ ys.val.map value = xs ∧ Pending raw last u tail := by
  obtain ⟨out,next,run,same,_,after⟩ := pending.samples count
  refine ⟨asVec (fromWords ∘ fromNative) out,next,?_ ,?_,after⟩
  · unfold ops.samples
    rw [run,bind_ok]
    rfl
  · rw [asVec_view, ← same]
    apply List.map_congr_left
    intro x _
    exact native_value x

theorem readValues (n : Usize) {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {xs : Point} {tail : List Event} (count : xs.length = n.val)
    (pending : Pending raw last t (xs.map Event.value ++ tail)) :
    ∃ ys u, ops.Transcript.next_scalars t n = ok (.Ok ys,u) ∧ vectorView ys = xs ∧
      Pending raw last u tail := by
  obtain ⟨out,next,run,same,_,after⟩ := pending.scalars count
  refine ⟨asVec fromNative out,next,?_ ,?_,after⟩
  · unfold ops.Transcript.next_scalars
    rw [run,bind_ok]
    rfl
  · simpa only [vectorView,asVec_view,Function.comp_def,native_value] using same

theorem readRounds (n : Usize) {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {rs : List Round} {tail : List Event} (initial : ops.F192) (count : n.val = rs.length)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    ∃ point claim u, ops.read_layer t n initial = ok (.Ok (point,claim),u) ∧
      point.val.map value = rs.map Round.t ∧ value claim = fold rs (value initial) ∧
      Pending raw last u tail := by
  obtain ⟨⟨answer,u⟩,run,p,c,eq,hs,hc,next⟩ := TapeBufferReader.found
    (RustGkrTape.layer rs initial n count pending)
  refine ⟨p,c,u,?_,hs,hc,next⟩
  unfold ops.read_layer
  change answer = .Ok (p,c) at eq
  rw [run,bind_ok,eq]
  rfl

end
end RustPackTape
