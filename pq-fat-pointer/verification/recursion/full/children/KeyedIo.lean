module
public import Keyed.Funs

@[expose] public section
namespace RustFullKeyed
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)
open RustFullReader (boundedSlice)

def control (count : Usize) (flags : U64) : U64 :=
  (UScalar.cast .U64 count) ||| ⟨flags.bv <<< 32⟩

def inputWords (cv : Slot) (m : Block) (counter : U64) (count : Usize) (flags : U64) : CompInput :=
  Array.from (cv.val ++ m.val ++ [counter,control count flags]) (by simp)

/-- The extracted call sends the checked 14 words to one compression.
    This fixes word order, the separate counter, and count/flag packing. -/
theorem call_exact [Compress] (cv : Slot) (m : Block) (counter : U64) (count : Usize) (flags : U64) :
    call cv m counter count flags = ops.Builder.compress () (inputWords cv m counter count flags) := by
  let empty : CompInput := Array.repeat 14#usize 0#u64
  obtain ⟨first,getFirst,_⟩ := found (Array.index_usize_spec cv 0#usize (by scalar_tac))
  let head : core.ops.range.RangeTo Usize := ⟨4#usize⟩
  obtain ⟨⟨s,put⟩,slice,_,len,putEq⟩ := found
    (Array.index_mut_SliceIndexRangeToUsizeSlice empty head (by decide))
  have moved : s.length = cv.to_slice.length := by rw [len,Array.length_to_slice]
  obtain ⟨new,copy,copyEq⟩ := found
    (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU64 s cv.to_slice moved)
  let withCv := put new
  have cvLen : cv.val.length = 4 := cv.property
  have mLen : m.val.length = 8 := m.property
  have cvWords : withCv.val = cv.val ++ List.replicate 10 0#u64 := by
    change (put new).val = _
    rw [putEq,copyEq,Array.val_to_slice,Array.repeat_val,boundedSlice _ _ _ (by scalar_tac)]
    simp [cvLen]
  let body : core.ops.range.Range Usize := ⟨4#usize,12#usize⟩
  obtain ⟨⟨s2,put2⟩,slice2,_,len2,putEq2⟩ := found
    (Array.index_mut_SliceIndexRangeUsizeSlice.step withCv body (by decide) (by decide))
  have moved2 : s2.length = m.to_slice.length := by rw [len2,Array.length_to_slice]; rfl
  obtain ⟨new2,copy2,copyEq2⟩ := found
    (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU64 s2 m.to_slice moved2)
  let withMessage := put2 new2
  have messageWords : withMessage.val = cv.val ++ m.val ++ [0#u64,0#u64] := by
    change (put2 new2).val = _
    rw [putEq2,copyEq2,Array.val_to_slice,cvWords]
    change (cv.val ++ List.replicate 10 0#u64).setSlice! 4 m.val = _
    rw [boundedSlice _ _ _ (by rw [List.length_append,List.length_replicate,cvLen,mLen]; omega)]
    have take : (cv.val ++ List.replicate 10 0#u64).take 4 = cv.val := by
      simpa only [cvLen] using (List.take_left (l₁ := cv.val) (l₂ := List.replicate 10 0#u64))
    rw [take,List.drop_append,List.drop_of_length_le (by omega),List.nil_append,cvLen,
      Nat.add_sub_cancel_left,List.drop_replicate,mLen]
    rfl
  obtain ⟨withCounter,setCounter,counterEq⟩ := found
    (Array.update_spec withMessage 12#usize counter (by scalar_tac))
  obtain ⟨allWords,setControl,controlEq⟩ := found
    (Array.update_spec withCounter 13#usize (control count flags) (by scalar_tac))
  have inputEq : allWords = inputWords cv m counter count flags := by
    apply Aeneas.Std.Array.ext
    rw [controlEq,Array.set_val_eq,counterEq,Array.set_val_eq,messageWords,inputWords,Array.from_val]
    change (((cv.val ++ m.val) ++ [0#u64,0#u64]).set 12 counter).set 13 (control count flags) = _
    have wordsLen : (cv.val ++ m.val).length = 12 := by simp [cvLen,mLen]
    rw [List.set_append_right _ _ (by omega),List.set_append_right _ _ (by omega),wordsLen]
    rfl
  have shifted : flags <<< (32#i32) = ok (⟨flags.bv <<< 32⟩ : U64) := by
    simp only [HShiftLeft.hShiftLeft,UScalar.shiftLeft_IScalar,UScalar.shiftLeft]
    rfl
  rw [call,getFirst,bind_ok,ops.builder,bind_ok,ops.Builder.zero,bind_ok]
  change (do
    let (s,put) ← core.array.Array.index_mut
      (core.ops.index.IndexMutSlice (core.slice.index.SliceIndexRangeToUsizeSlice U64)) empty head
    let first ← lift cv.to_slice
    let new ← core.slice.Slice.copy_from_slice core.marker.CopyU64 s first
    let (s2,put2) ← core.array.Array.index_mut
      (core.ops.index.IndexMutSlice (core.slice.index.SliceIndexRangeUsizeSlice U64)) (put new) body
    let second ← lift m.to_slice
    let new2 ← core.slice.Slice.copy_from_slice core.marker.CopyU64 s2 second
    let i ← ops.Builder.num () counter
    let wc ← Array.update (put2 new2) 12#usize i
    let z ← lift (UScalar.cast .U64 count)
    let f ← flags <<< 32#i32
    let word ← lift (z ||| f)
    let k ← ops.Builder.num () word
    let words ← Array.update wc 13#usize k
    ops.Builder.compress () words) = _
  have writeBody : core.array.Array.index_mut
      (core.ops.index.IndexMutSlice (core.slice.index.SliceIndexRangeUsizeSlice U64))
      (put new) body = ok (s2,put2) := slice2
  have wc : (put2 new2).update 12#usize counter = ok withCounter := setCounter
  have encode : (UScalar.cast .U64 count ||| (⟨flags.bv <<< 32⟩ : U64)) = control count flags := rfl
  simp only [bind_tc_eq,slice,bind_ok,copy,writeBody,copy2,ops.Builder.num,wc,
    shifted,lift,encode,setControl,inputEq]

end RustFullKeyed
