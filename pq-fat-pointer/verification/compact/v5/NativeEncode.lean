module
public import NativeEndian

/-! Canonical public statement encoding by the extracted compact::encode.
Every byte written by the bounded word loop is accounted for. -/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec
set_option maxHeartbeats 1500000
set_option maxRecDepth 4096

abbrev Wire := Aeneas.Std.Array U8 238#usize

theorem put (a b : Wire) (i k : Nat) (s : Slice U8)
    (write : b.val = a.val.setSlice! i s.val) (next : i+s.val.length=k) (limit : k ≤ 238) :
    (bytes b.to_slice).take k = (bytes a.to_slice).take i ++ bytes s := by
  have eq : bytes b.to_slice = (bytes a.to_slice).setSlice! i (bytes s) := by
    simp only [bytes,Array.to_slice,Slice.from_val,write,List.map_setSlice!]
  have len : (bytes a.to_slice).length = 238 := by simp
  have fit : (bytes s).length ≤ (bytes a.to_slice).length - i := by
    rw [len,bytes_length]; omega
  rw [eq,List.setSlice!,Nat.min_eq_left fit,List.take_length]
  have size : ((bytes a.to_slice).take i ++ bytes s).length = k := by
    rw [List.length_append,List.length_take,len,Nat.min_eq_left (by omega),bytes_length,next]
  exact List.take_left' size

theorem bitmap_loop (out : Wire) (a : Aeneas.Std.Array U32 32#usize)
    (i : Usize) (hi : i.val ≤ 32) :
    compact.encode_loop out a i ⦃ dst =>
      (bytes dst.to_slice).take 206 = (bytes out.to_slice).take (78+i.val*4) ++
        (a.val.drop i.val).flatMap (fun w => littleEndian 4 w.val) ⦄ := by
  rw [compact.encode_loop]
  simp only [lift,bind_ok]
  split
  · have low : i.val < 32 := by scalar_tac
    step as ⟨offset,hofs⟩
    step as ⟨start,hs⟩
    step as ⟨stop,he⟩
    step as ⟨dst,back,_,length,write⟩
    step as ⟨word,hw⟩
    step as ⟨part,hpart⟩
    step as ⟨j,hj⟩
    apply spec_mono (bitmap_loop (back part) a j (by scalar_tac))
    intro result eq
    have slot := put out (back part) start.val (78+j.val*4) part (write part)
      (by rw [hpart]; scalar_tac) (by scalar_tac)
    have idx : i.val < a.val.length := by scalar_tac
    rw [eq,slot,hpart,le32,hw,List.drop_eq_getElem_cons idx,List.flatMap_cons,hs,hofs,hj,
      List.append_assoc]
  · have done : i.val = 32 := by scalar_tac
    simp [spec_ok,done]
termination_by 32 - i.val
decreasing_by scalar_tac


theorem encode (st : statement.Statement) :
    compact.encode st ⦃ out => bytes out.to_slice = ReaderDecode.encode (flatten st) ⦄ := by
  unfold compact.encode
  simp only [lift,bind_ok]
  step as ⟨dst0,back0,_,length0,write0⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst0 _ (by rw [length0]; simp))
  intro part0 h0
  have p0 := put _ _ 0 32 part0 (write0 part0) (by rw [h0]; simp) (by decide)
  step as ⟨dst1,back1,_,length1,write1⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst1 _ (by rw [length1]; simp))
  intro part1 h1
  have p1 := put _ _ 32 64 part1 (write1 part1) (by rw [h1]; simp) (by decide)
  step as ⟨dst2,back2,_,length2,write2⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst2 _ (by rw [length2]; simp))
  intro part2 h2
  have p2 := put _ _ 64 72 part2 (write2 part2) (by rw [h2]; simp) (by decide)
  step as ⟨dst3,back3,_,length3,write3⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst3 _ (by rw [length3]; simp))
  intro part3 h3
  have p3 := put _ _ 72 76 part3 (write3 part3) (by rw [h3]; simp) (by decide)
  step as ⟨dst4,back4,_,length4,write4⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst4 _ (by rw [length4]; simp))
  intro part4 h4
  have p4 := put _ _ 76 78 part4 (write4 part4) (by rw [h4]; simp) (by decide)

  apply spec_bind (bitmap_loop _ _ 0#usize (by scalar_tac))
  intro out bitmap
  change (bytes out.to_slice).take 206 =
    (bytes (back4 part4).to_slice).take 78 ++ ReaderDecode.bitmapBytes st.context.bitmap at bitmap
  step as ⟨dst5,back5,_,length5,write5⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst5 _ (by rw [length5]; simp))
  intro part5 h5
  have p5 := put _ _ 206 238 part5 (write5 part5) (by rw [h5]; simp) (by decide)

  rw [spec_ok]
  rw [List.take_of_length_le (show (bytes (back5 part5).to_slice).length ≤ 238 by simp)] at p5
  rw [p5,bitmap,p4,p3,p2,p1,p0,h5,h4,h3,h2,h1,h0,le16,le32,TapeBuffer.native_le_bytes]
  simp only [ReaderDecode.encode,flatten,List.take_zero,List.nil_append,List.append_assoc]

end Compact.Portable.NativeInstance
