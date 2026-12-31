module
public import Coeff.Views
@[expose] public section
namespace RustCoefficientInput
open Aeneas Aeneas.Std Result WP FlatProtocol ScalarBridge
open RustPackCoeff (value)
noncomputable section

structure Geometry (n : Nat) (groups block height : Usize) : Prop where
  pivot : 8 + block.val ≤ n
  capacity : 8 + block.val ≤ Usize.max
  active : 0 < groups.val
  partition : groups.val ≤ 2^(n-(8+block.val))
  indexBits : n-(8+block.val) < System.Platform.numBits
  hdim : height.val < UScalarTy.Usize.numBits
  room : 3*groups.val ≤ 2^height.val

theorem coefficients_exact {α β : Type} (layout : ops.HashLayout α)
    (eqTable : core.ops.function.Fn β (Slice F) V) (ctx : α)
    (opening : ops.BlakeOpening) (env : β) (groups block height : Usize)
    (groupCount : layout.groups ctx = ok groups)
    (blockSize : layout.block_log ctx = ok block)
    (highLog : layout.high_log ctx = ok height)
    (computed : ∀ p, p.val.length < System.Platform.numBits → spec (eqTable.call env p) fun out =>
      out.val.map RustWide.toE = weights (p.val.map RustWide.toE))
    (size : Geometry opening.point.val.length groups block height) :
    spec (coefficients layout eqTable ctx opening env) fun (low,out) =>
      let point := opening.point.val.map (value ∘ fromWords)
      low.val.map value = point.take 6 ++ (point.drop 8).take block.val ∧
        out.val.map value = Compact.Packing.coefficients groups.val block.val height.val point := by
  unfold coefficients
  let start := alloc.vec.Vec.with_capacity F opening.point.len
  have fits : start.val.length + opening.point.val.length ≤ Usize.max := by
    simpa only [start, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new, alloc.vec.Vec.from_val,
      List.length_nil, Nat.zero_add] using opening.point.property
  apply spec_bind (convert_loop opening.point start 0#usize opening.point.val.length (by simp) fits)
  intro point hp
  simp [start, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new] at hp
  have len : point.val.length = opening.point.val.length := by simp [hp]
  simp only [blockSize,bind_ok]
  apply spec_bind (Usize.add_spec (x := 8#usize) (y := block) (by exact size.capacity))
  intro pivot hPivot
  change pivot.val = 8 + block.val at hPivot
  have need := size.pivot
  apply spec_bind (alloc.vec.Vec.index_RangeTo_spec point ⟨6#usize⟩ (by
    change 6 ≤ point.val.length
    omega))
  rintro first ⟨hfirst,lfirst⟩
  apply spec_bind (alloc.slice.Slice.to_vec_spec ops.F192.Insts.CoreCloneClone first (fun _ _ => rfl))
  intro low copied
  apply spec_bind (alloc.vec.Vec.index_Range_spec point ⟨8#usize,pivot⟩ (by scalar_tac) (by
    change pivot.val ≤ point.val.length; omega))
  rintro middle ⟨hmiddle,lmiddle⟩
  have enough : low.val.length + middle.val.length ≤ Usize.max := by
    have ll : low.val.length = 6 := by
      change first.val.length = 6 at lfirst
      exact (congrArg Slice.length copied.symm).trans lfirst
    change middle.val.length = pivot.val - 8 at lmiddle
    have := size.capacity
    omega
  apply spec_bind (extend_exact low middle enough)
  intro coordinates hl
  apply spec_bind (alloc.vec.Vec.index_Range_spec point ⟨6#usize,8#usize⟩ (by decide) (by
    change 8 ≤ point.val.length; omega))
  rintro wordPoint ⟨hw,lw⟩
  apply spec_bind (computed wordPoint (by
    change wordPoint.val.length = 2 at lw
    rw [lw]
    exact lt_of_lt_of_le (by decide) System.Platform.le_numBits))
  intro wordWeights wordLaw
  apply spec_bind (alloc.vec.Vec.index_RangeFrom_spec point ⟨pivot⟩ (by
    change pivot.val ≤ point.val.length; omega))
  rintro callPoint ⟨hc,lc⟩
  apply spec_bind (computed callPoint (by
    change callPoint.val.length = point.val.length - pivot.val at lc
    rw [lc,len,hPivot]
    exact size.indexBits))
  intro callWeights callLaw
  simp only [groupCount,highLog,bind_ok]
  have wordView : wordWeights.deref.val = wordWeights.val := by simp [alloc.vec.Vec.deref]
  have callView : callWeights.deref.val = callWeights.val := by simp [alloc.vec.Vec.deref]
  have wordLen : wordWeights.val.length = 4 := by
    simpa [weights_length, lw, Slice.length] using congrArg List.length wordLaw
  have callLen : callWeights.val.length = 2^(opening.point.val.length-(8+block.val)) := by
    simpa [weights_length, Slice.length, lc, alloc.vec.Vec.length, len, hPivot] using congrArg List.length callLaw
  have wfit : 3 ≤ wordWeights.deref.val.length := by rw [wordView,wordLen]; decide
  have cfit : groups.val ≤ callWeights.deref.val.length := by rw [callView,callLen]; exact size.partition
  let model := opening.point.val.map (value ∘ fromWords)
  have onWords : wordPoint.val.map value = (model.drop 6).take 2 := by
    simp [model, hw, hp, List.slice, List.map_map, List.map_drop, List.map_take]
  have onCalls : callPoint.val.map value = model.drop (8+block.val) := by
    simp [model,hc,hPivot,hp,List.map_map,List.map_drop]
  apply spec_bind (RustPackCoeff.table_eq callWeights.deref wordWeights.deref groups height model block.val
    size.active cfit wfit size.hdim size.room
    (fun i h => by
      rw [callView]
      exact weight_scalar callPoint.val _ callWeights.val onCalls callLaw i (by rw [callLen]; exact lt_of_lt_of_le h size.partition))
    (fun i h => by
      rw [wordView]
      exact weight_scalar wordPoint.val _ wordWeights.val onWords wordLaw i (by rw [wordLen]; omega)))
  intro out h
  rw [spec_ok]
  refine ⟨?_,h⟩
  have fromSlice : low.val = first.val := congrArg Slice.val copied.symm
  simp [hl, fromSlice, hfirst, hmiddle, hPivot, hp, List.slice, List.map_map, List.map_take, List.map_drop]

end
end RustCoefficientInput
