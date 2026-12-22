module
public import NativeParentHash
public import MerkleLeafImage

@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce MerkleFrontier
set_option maxHeartbeats 1200000

abbrev ByteVec := alloc.vec.Vec U8

private theorem append_loop (v : ByteVec) (word : Array U8 8#usize) (i : Usize)
    (n : Nat) (size : i.val+n = 8) (room : v.val.length+n ≤ Usize.max) :
    merkle.append_word_loop v word i ⦃ out =>
      out.val = v.val ++ word.val.drop i.val ⦄ := by
  induction n generalizing v i with
  | zero =>
    have stop : ¬ i < 8#usize := by scalar_tac
    rw [merkle.append_word_loop,ite_eq_right stop,spec_ok]
    simp [List.drop_of_length_le (show word.val.length ≤ i.val by simpa using size.symm.le)]
  | succ n ih =>
    have more : i < 8#usize := by scalar_tac
    have idx : i.val < word.val.length := by simp; omega
    rw [merkle.append_word_loop,ite_eq_left more]
    apply spec_bind (Array.index_usize_spec word i idx)
    rintro _ rfl
    apply spec_bind (alloc.vec.Vec.push_spec v _ (by omega))
    intro next pushed
    step as ⟨j,hj⟩
    apply spec_mono (ih next j (by omega) (by simp [pushed]; omega))
    intro out h
    rw [h,pushed,hj,List.drop_eq_getElem_cons idx]
    simp [List.append_assoc]

theorem append_word (v : ByteVec) (word : Array U8 8#usize)
    (room : v.val.length+8 ≤ Usize.max) :
    merkle.append_word v word ⦃ out => out.val = v.val ++ word.val ⦄ := by
  simpa [merkle.append_word] using append_loop v word 0#usize 8 (by decide) room

def wireWord (k : field.K) : List U8 := (core.num.U64.to_le_bytes k).val

private theorem leaf_loop (v : ByteVec) (src : Slice field.K) (i : Usize)
    (n : Nat) (size : i.val+n = src.val.length) (room : v.val.length+8*n ≤ Usize.max) :
    merkle.leaf_bytes_loop src v i ⦃ out =>
      out.val = v.val ++ (src.val.drop i.val).flatMap wireWord ⦄ := by
  induction n generalizing v i with
  | zero =>
    have stop : ¬ i < src.len := by scalar_tac
    rw [merkle.leaf_bytes_loop,ite_eq_right stop,spec_ok]
    simp [List.drop_of_length_le (show src.val.length ≤ i.val by omega)]
  | succ n ih =>
    have more : i < src.len := by scalar_tac
    have idx : i.val < src.val.length := by omega
    rw [merkle.leaf_bytes_loop,ite_eq_left more]
    apply spec_bind (Slice.index_usize_spec src i idx)
    rintro _ rfl
    simp only [field.K.to_bytes,lift,bind_ok]
    apply spec_bind (append_word v _ (by omega))
    intro next pushed
    step as ⟨j,hj⟩
    apply spec_mono (ih next j (by omega) (by simp [pushed]; omega))
    intro out h
    rw [h,pushed,hj,List.drop_eq_getElem_cons idx,List.flatMap_cons]
    simp [wireWord,List.append_assoc]

theorem leaf_bytes (src : Slice field.K) (room : 8*src.val.length ≤ Usize.max) :
    merkle.leaf_bytes src ⦃ out =>
      bytes out.deref = encodeWords (src.val.map (fun k => k.val)) ⦄ := by
  unfold merkle.leaf_bytes
  step as ⟨cap,hcap⟩
  apply spec_mono (leaf_loop (alloc.vec.Vec.with_capacity U8 cap) src 0#usize
    src.val.length (by simp) (by simpa [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new,alloc.vec.Vec.from_val] using room))
  intro out h
  simp only [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new,alloc.vec.Vec.from_val,
    show (0#usize).val = 0 by rfl,List.drop_zero,List.nil_append] at h
  simp only [bytes,alloc.vec.Vec.deref,Slice.from_val,h,List.map_flatMap,wireWord,encodeWords,List.flatMap_map]
  congr 1
  funext k
  simpa only [bytes,Array.val_to_slice] using TapeBuffer.native_le_bytes k

theorem native_leaf (src : Slice field.K) (size : src.val.length ≤ 128) :
    merkle.hash_leaf src ⦃ out =>
      bytes out.to_slice = Hash.hash "WHIR/leaf" (encodeWords (src.val.map (fun k => k.val))) ⦄ := by
  unfold merkle.hash_leaf
  have enough : 8*src.val.length ≤ Usize.max := by scalar_tac
  apply spec_bind (leaf_bytes src enough)
  intro row image
  have fits : row.deref.val.length ≤ 1024 := by
    have length : (bytes row.deref).length = 8*src.val.length := by
      have encoded (xs : List Nat) : (encodeWords xs).length = 8*xs.length := by
        induction xs with
        | nil => rfl
        | cons x xs ih => simp [encodeWords] at ih ⊢; omega
      rw [image,encoded,List.length_map]
    have same : (bytes row.deref).length = row.deref.val.length := List.length_map _
    omega
  unfold compact.whir_leaf
  apply spec_bind (TapeSponge.whir_leaf_exact row.deref fits)
  rintro _ ⟨out,rfl,h⟩
  rw [spec_ok]
  rw [image] at h
  simpa only [bytes,rootBytes,Array.val_to_slice] using h

end Compact.Portable.ReaderLeaves
