module
import all Aeneas.Data.List.List
public import ReaderBack
public import ReaderDecode
public import MerkleRows

/-! Projected little-endian leaf decoding preserves leading padding and
    all complete words. No divisibility premise is needed for the loop. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce MerkleFrontier

set_option maxHeartbeats 1100000
set_option maxRecDepth 2048

abbrev Leaf := alloc.vec.Vec field.K

def values (leaf : Leaf) : List Nat := leaf.val.map (fun k => k.val)

private theorem words_loop (n : Nat) (leaf : Leaf) (row : Slice U8)
    (count : row.val.length / 8 = n) (space : leaf.val.length + n ≤ Usize.max) :
    transcript.Transcript.merkle_words_loop leaf row ⦃ out =>
      values out = values leaf ++ unpack n (bytes row) ⦄ := by
  induction n generalizing leaf row with
  | zero =>
    have small : ¬ row.len ≥ 8#usize := by scalar_tac
    rw [transcript.Transcript.merkle_words_loop]
    simp [small,unpack]
  | succ n ih =>
    have fits : row.len ≥ 8#usize := by scalar_tac
    rw [transcript.Transcript.merkle_words_loop]
    simp only [fits,↓reduceIte]
    step as ⟨part,rest,plen,rlen,hp,hr⟩
    step as ⟨s,back,hs,hb⟩
    have size : s.length = part.length := by simp [hs,plen]
    apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 s part size)
    intro out eq
    have plen' : part.val.length = (8#usize).val := plen
    have head : (core.num.U64.from_le_bytes (back out)).val = low 8 (bytes row) := by
      rw [ReaderDecode.le64,hb,eq]
      simp only [bytes,Array.val_to_slice,Array.from_slice_val _ part plen',hp,
        List.map_take,low]
    have left : rest.val.length / 8 = n := by
      rw [hr,List.length_drop]
      omega
    have tail : bytes rest = (bytes row).drop 8 := by
      simp only [bytes,hr,List.map_drop]
    simp only [lift,bind_ok]
    step as ⟨next,hnext⟩
    apply spec_mono (ih next rest left (by rw [hnext,List.length_append]; simp; omega))
    intro x post
    rw [post,tail,unpack]
    simp [values,hnext,head]

theorem words (leaf : Leaf) (row : Slice U8)
    (space : leaf.val.length + (bytes row).length / 8 ≤ Usize.max) :
    transcript.Transcript.merkle_words leaf row ⦃ out =>
      values out = values leaf ++ unpack ((bytes row).length / 8) (bytes row) ⦄ := by
  exact words_loop _ leaf row (by simp [bytes]) space

theorem zeros (width pad : Usize) :
    alloc.vec.Vec.resize field.K.Insts.CoreCloneClone (alloc.vec.Vec.with_capacity field.K width)
      pad field.K.ZERO ⦃ leaf => values leaf = List.replicate pad.val 0 ⦄ := by
  apply spec_mono (alloc.vec.Vec.resize_spec _ _ _ _ rfl)
  intro leaf eq
  simp [values,eq,List.resize,alloc.vec.Vec.with_capacity,alloc.vec.Vec.new,field.K.ZERO]

theorem row (leaf : Leaf) (p : Slice U8) (count width : Usize)
    (fits : count.val ≤ width.val)
    (padding : values leaf = List.replicate (width.val - count.val) 0)
    (size : (bytes p).length = 8 * count.val) :
    transcript.Transcript.merkle_words leaf p ⦃ out =>
      values out = leafWords count.val width.val (bytes p) ⦄ := by
  have len : leaf.val.length = width.val - count.val := by
    simpa [values] using congrArg List.length padding
  have count_eq : (bytes p).length / 8 = count.val := by
    rw [size,Nat.mul_div_cancel_left count.val (by decide)]
  apply spec_mono (words leaf p (by rw [len,count_eq]; scalar_tac))
  intro out eq
  rw [eq,padding,count_eq,leafWords]

end Compact.Portable.ReaderLeaves
