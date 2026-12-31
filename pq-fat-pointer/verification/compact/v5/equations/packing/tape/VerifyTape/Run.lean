module
import all TapeBufferReader
public import VerifyTape.Read
@[expose] public section
namespace RustPackTape
open Aeneas Aeneas.Std WP Result
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round atIndex mul dot)
open Compact.Portable Compact.Portable.NativeInitial Compact.Portable.PackTape
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1900000
set_option maxRecDepth 2600

def Accepted {g : Shape} (p : Data g) (opening : ops.BlakeOpening)
    (raw : Bytes) (last : Cursor) (tail : List Event)
    (out : core.result.Result (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E) ops.VerifierError)
    (t : ops.Transcript) : Prop :=
  if PackTape.Data.check p (vectorView opening.point) (vectorView opening.slices) then
    ∃ point slices, out = .Ok (point,slices) ∧
      (vectorView point,vectorView slices) = PackTape.Data.output p (vectorView opening.point) ∧
      Pending raw last t tail
  else out = .Err 1#u8

theorem run {α : Type} (layout : ops.HashLayout α) (ctx : α) (g : Shape)
    (opening : ops.BlakeOpening) (groups block height : Usize)
    (counts : layout.groups ctx = ok groups ∧ groups.val = g.groups)
    (blocks : layout.block_log ctx = ok block ∧ block.val = g.blockLog)
    (depths : layout.high_log ctx = ok height ∧ height.val = g.highLog)
    (size : RustCoefficientInput.Geometry opening.point.val.length groups block height)
    (room : 6 + block.val + height.val ≤ Usize.max)
    {raw : Bytes} {last : Cursor} {t : ops.Transcript} {tail : List Event} (p : Data g)
    (pending : Pending raw last t (p.events ++ tail)) :
    spec (verify layout t ctx opening) fun (out,u) => Accepted p opening raw last tail out u := by
  unfold PackTape.Data.events at pending
  simp only [List.append_assoc] at pending
  obtain ⟨⟨low,coeff⟩,init,lowView,coeffView⟩ := TapeBufferReader.found
    (fixed_coefficients layout ctx opening groups block height counts.1 blocks.1 depths.1 size)
  obtain ⟨random,sampled,samples,draw,pending⟩ := readSamples 64#usize p.randomCount pending
  obtain ⟨initial,start,dotEq⟩ := TapeBufferReader.found
    (sample_dot layout random opening.slices.deref)
  have packedIn : opening.slices.deref.val = opening.slices.val := by simp [alloc.vec.Vec.deref]
  rw [packedIn,draw] at dotEq
  have count : height.val = p.rounds.length := depths.2.trans p.roundCount.symm
  obtain ⟨point,claim,folded,rounds,hs,hc,pending⟩ := readRounds height initial count pending
  obtain ⟨out,u,values,readEq,pending⟩ := readValues 64#usize p.sliceCount pending
  have psize : point.val.length = height.val := by
    simpa only [List.length_map,count] using congrArg List.length hs
  have atView : point.deref.val = point.val := by simp [alloc.vec.Vec.deref]
  obtain ⟨weights,table,weightView⟩ := TapeBufferReader.found
    (RustEqChecked.valuesChecked point.deref (by rw [atView,psize,← UScalarTy.Usize_numBits_eq]; exact size.hdim))
  have finalWeights : weights.val.map value = (List.range (2^height.val)).map (atIndex (p.rounds.map Round.t)) := by
    change weights.val.map value = (List.range (2^point.deref.val.length)).map (atIndex (point.deref.val.map value)) at weightView
    rw [atView,psize,hs] at weightView
    exact weightView
  have populated : (coeff.val.map value).length ≤ 2^height.val := by
    rw [coeffView,Compact.Packing.size groups.val block.val height.val _ size.room]
  have guardLaw : (value claim ==
      mul (dot (coeff.val.map value) (weights.val.map value))
        (dot (random.val.map value) (out.val.map wordValue))) =
      PackTape.Data.check p (vectorView opening.point) (vectorView opening.slices) := by
    rw [hc,dotEq,finalWeights,dot_mle _ _ _ populated,coeffView,Compact.Packing.weight,draw]
    unfold vectorView at readEq
    rw [readEq,counts.2,blocks.2]
    rfl
  have lowSize : low.val.length ≤ 6 + block.val := by
    have hh := congrArg List.length lowView
    simp only [List.length_map,List.length_append,List.length_take] at hh
    omega
  apply spec_mono (complete layout ctx t sampled folded u opening low coeff random point weights
    out claim initial height init samples depths.1 start rounds values table (by omega))
  rintro ⟨decision,after⟩ ⟨rfl,h⟩
  unfold Accepted
  rw [guardLaw] at h
  by_cases guardPass : PackTape.Data.check p (vectorView opening.point) (vectorView opening.slices) = true
  all_goals simp only [guardPass, ite_true, ite_false] at h ⊢
  · obtain ⟨q,set,ordered⟩ := h
    refine ⟨q,out,set,?_ ,pending⟩
    apply Prod.ext
    · simp only [vectorView,ordered,List.map_append,List.map_map,Function.comp_def,word_value,
        lowView,hs,blocks.2,PackTape.Data.output]
    · exact readEq
  · exact h

end
end RustPackTape
