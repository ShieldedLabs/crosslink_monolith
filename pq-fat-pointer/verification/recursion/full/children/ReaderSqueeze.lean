module
public import ReaderFrame

@[expose] public section
namespace RustFullReader
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)

def lowHalf (y : Block) : Slot :=
  Array.from (y.val.take 4) (by simp)

def highHalf (y : Block) : Slot :=
  Array.from (y.val.drop 4) (by rw [List.length_drop]; exact congrArg (·-4) y.property)

def emptyPending : alloc.vec.Vec Slot := alloc.vec.Vec.from [] (by simp)

/-- Check initialization, every slot write, selection by pending length,
    the key passed to the hash, and both output halves. The hash callback
    is explicit so this statement also preserves callback rejection. -/
theorem squeeze_exact [BlockHash] (self : Reader) (width : self.pending.val.length ≤ 4) :
    ∃ blocks : Slice Block,
      blocks.val.length = self.pending.val.length/2+1 ∧
      (blocks.val.flatMap (·.val)) =
        (frameWords self.cv self.pending.val).take (8*(self.pending.val.length/2+1)) ∧
      self.squeeze = (do
        let y ← ops.hash.keyed stepKey blocks
        ok (lowHalf y,{self with cv := highHalf y, pending := emptyPending})) := by
  let a := Array.repeat 8#usize (0#u64)
  let init := Array.repeat 3#usize a
  have getBlock := Array.index_mut_usize_spec init 0#usize (by scalar_tac)
  obtain ⟨⟨firstBlock,back⟩,get,getEq,backEq⟩ := found getBlock
  let upto : core.ops.range.RangeTo Usize := ⟨4#usize⟩
  obtain ⟨⟨s,put⟩,slice,_,len,putEq⟩ := found
    (Array.index_mut_SliceIndexRangeToUsizeSlice firstBlock upto (by decide))
  have copiedLen : s.length = self.cv.to_slice.length := by
    rw [len,Array.length_to_slice]
  obtain ⟨copied,copy,copyEq⟩ := found
    (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU64 s self.cv.to_slice copiedLen)
  let pending := self.pending.deref
  have pendingEq : pending.val = self.pending.val := by simp [pending,alloc.vec.Vec.deref,alloc.vec.Vec.val]
  let iter : Slots := ⟨⟨pending,0⟩,0#usize⟩
  let withCv := back (put copied)
  have initShape : flatBlocks init = List.replicate 24 (0#u64) := by
    unfold flatBlocks
    rw [Array.repeat_val]
    change (([a,a,a] : List Block).flatMap (·.val)) = _
    simp only [List.flatMap_cons,List.flatMap_nil,List.append_nil,a,Array.repeat_val]
    decide
  have blockEq : firstBlock = a := by
    rw [getEq]
    rfl
  have wrote : flatBlocks withCv = frameWords self.cv (pending.val.take iter.iter.i) := by
    have entry : (put copied).val = a.val.setSlice! 0 self.cv.val := by
      rw [putEq,copyEq,Array.val_to_slice,blockEq]
    have index0 : 0 < init.val.length := by scalar_tac
    have inner : init.val[0].val = a.val := rfl
    have flat := flatMap_setSlice (fun v : Block => v.val) init.val 8 0 0 self.cv.val
      (put copied) (fun x => x.property) index0
      (by rw [show self.cv.val.length = 4 from self.cv.property]; decide) (by rwa [inner])
    change (back (put copied)).val.flatMap (·.val) = _
    rw [backEq,Array.set_val_eq]
    change (init.val.set 0 (put copied)).flatMap (·.val) = frameWords self.cv []
    rw [flat]
    change (flatBlocks init).setSlice! 0 self.cv.val = _
    rw [initShape,boundedSlice _ _ _ (by scalar_tac)]
    simp [frameWords,show self.cv.val.length = 4 from self.cv.property]
  have slots : iter.iter.slice.val = self.pending.val := pendingEq
  obtain ⟨filled,loop,frame⟩ := loopFrame iter withCv self.cv rfl (by rw [slots]; exact width) wrote
  rw [slots] at frame
  have loopExact : Reader.squeeze_loop iter (back (put copied)) = ok filled := loop
  have iterStart :
      core.iter.traits.iterator.Iterator.enumerate.trait_default iterSlots
        ⟨pending,0⟩ = ok iter := rfl
  let n := alloc.vec.Vec.len self.pending
  have nVal : n.val = self.pending.val.length := rfl
  obtain ⟨half,div,halfVal⟩ := UScalar.div_spec n (y := 2#usize) (by scalar_tac)
  obtain ⟨size,add,sizeVal⟩ := found (Usize.add_spec (x := half) (y := 1#usize) (by scalar_tac))
  have sizeEq : size.val = self.pending.val.length/2+1 := by scalar_tac
  let take : core.ops.range.RangeTo Usize := ⟨size⟩
  have canTake : take.end ≤ filled.to_slice.length := by scalar_tac
  obtain ⟨blocks,taken,takeEq,blockLen⟩ := found
    (core.slice.index.SliceIndexRangeToUsizeSlice.index.step_spec take filled.to_slice canTake)
  have takenExact : core.slice.index.SliceIndexRangeToUsizeSlice.index ⟨size⟩
      filled.to_slice = ok blocks := taken
  refine ⟨blocks,by rw [← sizeEq]; exact blockLen,?_,?_⟩
  · rw [takeEq,Array.val_to_slice]
    have sliceAsTake : filled.val.slice 0 take.end = filled.val.take size.val := by
      simp [List.slice,take]
    rw [sliceAsTake,flatMap_take _ _ 8 (fun (a : Block) _ => a.property),sizeEq]
    change (flatBlocks filled).take _ = _
    rw [frame]
  · rw [Reader.squeeze,ops.Builder.zero,bind_ok]
    change (do
      let (a1, back1) ← Array.index_mut_usize init 0#usize
      let (s, back2) ← core.array.Array.index_mut
        (core.ops.index.IndexMutSlice (core.slice.index.SliceIndexRangeToUsizeSlice U64))
        a1 upto
      let cv ← lift self.cv.to_slice
      let cp ← core.slice.Slice.copy_from_slice core.marker.CopyU64 s cv
      let cursor ← core.slice.Slice.iter pending
      let enumerate ← core.iter.traits.iterator.Iterator.enumerate.trait_default iterSlots cursor
      let completed ← Reader.squeeze_loop enumerate (back1 (back2 cp))
      let sk ← ops.proof_hash.STEP
      let half ← n / 2#usize
      let size ← half + 1#usize
      let b ← core.array.Array.index
        (core.ops.index.IndexSlice (core.slice.index.SliceIndexRangeToUsizeSlice Block)) completed ⟨size⟩
      let y ← ops.hash.keyed sk b
      let s5 ← lift y.to_slice
      let option ← core.slice.Slice.last_chunk 4#usize s5
      let high ← core.option.Option.unwrap option
      let v ← alloc.vec.Vec.clear alloc.alloc.Global self.pending
      let low ← ops.hash.low y
      ok (low, {self with cv := high, pending := v})) = _
    simp only [bind_tc_eq,get,slice,bind_ok,lift,copy,core.slice.Slice.iter,
      iterStart,loopExact,ops.proof_hash.STEP,div,add,Array.index_SliceIndexRangeToUsizeSlice,takenExact]
    congr 1
    funext y
    have last : core.slice.Slice.last_chunk 4#usize y.to_slice = ok (some (highHalf y)) := by
      simp only [core.slice.Slice.last_chunk,Array.val_to_slice,
        show y.val.length = 8 from y.property,
        dite_eq_left (show (4#usize).val ≤ 8 by decide)]
      rfl
    simp only [last,bind_ok,core.option.Option.unwrap,alloc.vec.Vec.clear,ops.hash.low,
      lowHalf,emptyPending,Result.ofOption]

end RustFullReader
