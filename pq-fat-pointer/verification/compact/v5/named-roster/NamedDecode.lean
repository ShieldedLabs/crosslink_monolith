module
public import RustDecode
public import PathVector

@[expose] public section
namespace NamedRoster.Decode
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open NamedRoster.Frame Compact.Portable.PathCount Compact.Portable.PathWords

def field (raw : Bytes) (start width : Nat) : Bytes := (raw.drop start).take width

private theorem block (n : Usize) (raw : Slice U8) (start : Usize)
    (fits : start.val + n.val ≤ raw.val.length) :
    RustDecode.block n raw start ⦃ a => bytes a.to_slice = field (bytes raw) start.val n.val ⦄ := by
  unfold RustDecode.block
  step as ⟨s, back, hs, hb⟩
  step as ⟨stop, he⟩
  step as ⟨part, hp, hl⟩
  have length : part.val.length = n.val := by simp only [Slice.length] at hl; omega
  have size : s.length = part.length := by simp [hs, length]
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 s part size)
  intro result eq
  rw [spec_ok, eq, hb]
  simp only [field, bytes, Array.to_slice, Slice.from_val, Array.from_slice_val _ part length,
    hp, List.slice, he, Nat.add_sub_cancel_left, List.map_take, List.map_drop]

private theorem toBits {n : Usize} (a : Std.Array U8 n) :
    (bytes a.to_slice).map UInt8.toBitVec = a.val.map U8.bv := by
  simp [bytes, Function.comp_def, List.map_map]

private theorem takenBits {n : Usize} (a : Std.Array U8 n) :
    ((bytes a.to_slice).take n.val).map UInt8.toBitVec = a.val.map U8.bv := by
  rw [List.take_of_length_le (by simp)]
  exact toBits a

private theorem le16 (a : Std.Array U8 2#usize) :
    (core.num.U16.from_le_bytes a).val = low 2 (bytes a.to_slice) := by
  simp only [low, core.num.U16.from_le_bytes, UScalar.val, BitVec.toNat_cast]
  exact congrArg (fun xs => (BitVec.fromLEBytes xs).toNat) (takenBits a).symm

private theorem le32 (a : Std.Array U8 4#usize) :
    (core.num.U32.from_le_bytes a).val = low 4 (bytes a.to_slice) := by
  simp only [low, core.num.U32.from_le_bytes, UScalar.val, BitVec.toNat_cast]
  exact congrArg (fun xs => (BitVec.fromLEBytes xs).toNat) (takenBits a).symm

private theorem le64 (a : Std.Array U8 8#usize) :
    (core.num.U64.from_le_bytes a).val = low 8 (bytes a.to_slice) := by
  simp only [low, core.num.U64.from_le_bytes, UScalar.val, BitVec.toNat_cast]
  exact congrArg (fun xs => (BitVec.fromLEBytes xs).toNat) (takenBits a).symm

def BitmapAt (raw : Bytes) (bitmap : Bitmap) (upto : Nat) : Prop :=
  ∀ w, w < upto → ∀ h : w < 32,
    (bitmap.val[w]'(by simpa using h)).val = low 4 (field raw (78 + 4*w) 4)

private theorem read_bitmap_loop (raw : Slice U8) (length : raw.val.length = 238)
    (words : Bitmap) (i : Usize) (bound : i.val ≤ 32) (old : BitmapAt (bytes raw) words i.val) :
    RustDecode.bitmap_loop raw words i ⦃ out => BitmapAt (bytes raw) out 32 ⦄ := by
  rw [RustDecode.bitmap_loop]
  split
  · have hi : i.val < 32 := by scalar_tac
    step as ⟨offset, off⟩
    step as ⟨start, atWord⟩
    apply spec_bind (block 4#usize raw start (by scalar_tac))
    intro input read
    simp only [lift, bind_ok]
    apply spec_bind (Array.update_spec words i (core.num.U32.from_le_bytes input) (by simp [hi]))
    rintro _ rfl
    step as ⟨next, advanced⟩
    apply read_bitmap_loop raw length _ next (by omega)
    intro w hw fit
    simp only [Array.set_val_eq, List.getElem_set]
    split
    · rename_i same
      subst w
      rw [le32, read, atWord, off]
      rfl
    · exact old w (by omega) fit
  · have done : i.val = 32 := by scalar_tac
    rw [spec_ok]
    simpa only [done] using old
termination_by 32 - i.val
decreasing_by scalar_decr_tac

private theorem read_bitmap (raw : Slice U8) (length : raw.val.length = 238) :
    RustDecode.bitmap raw ⦃ out => BitmapAt (bytes raw) out 32 ⦄ := by
  unfold RustDecode.bitmap
  exact read_bitmap_loop raw length _ _ (by scalar_tac) (by simp [BitmapAt])

structure Matches (raw : Bytes) (fields : RustDecode.Fields) : Prop where
  namespaceBytes : bytes fields.«namespace».to_slice = field raw 0 32
  tfc : bytes fields.tfc_hash.to_slice = field raw 32 32
  height : fields.height.val = low 8 (field raw 64 8)
  round : fields.round.val = low 4 (field raw 72 4)
  seats : fields.seats.val = low 2 (field raw 76 2)
  bitmap : BitmapAt raw fields.bitmap 32
  roster : bytes fields.roster.to_slice = field raw 206 32

theorem statement (raw : Slice U8) :
    RustDecode.statement raw ⦃ out =>
      match out with
      | none => (bytes raw).length ≠ 238
      | some fields => (bytes raw).length = 238 ∧ Matches (bytes raw) fields ⦄ := by
  simp only [RustDecode.statement, RustDecode.BYTES]
  split
  · have length : raw.val.length ≠ 238 := by scalar_tac
    simpa only [spec_ok, bytes_length] using length
  have length : raw.val.length = 238 := by scalar_tac
  apply spec_bind (block 32#usize raw 0#usize (by scalar_tac))
  intro ns hns
  apply spec_bind (block 32#usize raw 32#usize (by scalar_tac))
  intro tfc htfc
  apply spec_bind (block 8#usize raw 64#usize (by scalar_tac))
  intro height hheight
  simp only [lift, bind_ok]
  apply spec_bind (block 4#usize raw 72#usize (by scalar_tac))
  intro round hround
  apply spec_bind (block 2#usize raw 76#usize (by scalar_tac))
  intro seats hseats
  apply spec_bind (read_bitmap raw length)
  intro bitmap hbitmap
  apply spec_bind (block 32#usize raw 206#usize (by scalar_tac))
  intro roster hroster
  rw [spec_ok]
  refine ⟨by simpa using length, ⟨hns, htfc, ?_, ?_, ?_, hbitmap, hroster⟩⟩
  · rw [le64, hheight]
    rfl
  · rw [le32, hround]
    rfl
  · rw [le16, hseats]
    rfl

private theorem field_length (raw : Bytes) (start width : Nat) (fits : start + width ≤ raw.length) :
    (field raw start width).length = width := by
  simp only [field, List.length_take, List.length_drop]
  omega

theorem low_bit (xs : Bytes) (width j : Nat)
    (fits : width ≤ xs.length) (bound : j < 8 * width) :
    (low width xs).testBit j = (Pilot.byte xs (j / 8)).testBit (j % 8) := by
  unfold low
  have index : j < 8 * ((xs.take width).map UInt8.toBitVec).length := by
    simpa [Nat.min_eq_left fits] using bound
  have bit := BitVec.fromLEBytes_getElem ((xs.take width).map UInt8.toBitVec) j index
  rw [BitVec.getElem_eq_testBit_toNat, List.getElem_map] at bit
  rw [bit, List.getElem_take, Pilot.byte, List.getElem?_eq_getElem (by omega : j/8 < xs.length)]
  rfl

theorem bitmap_selected (raw : Bytes) (fields : RustDecode.Fields) (size : raw.length = 238)
    (parsed : Matches raw fields) (i : Nat) (hi : i < 1024) :
    bit fields.bitmap i = decide (Pilot.selected raw i) := by
  have wordIndex : i / 32 < 32 := by omega
  have wordRead := parsed.bitmap (i/32) wordIndex wordIndex
  rw [bit, dite_eq_left hi, wordRead]
  have fits : 78 + 4 * (i / 32) + 4 ≤ raw.length := by omega
  rw [low_bit _ 4 (i % 32) (by rw [field_length _ _ _ fits]) (by omega)]
  apply Bool.eq_iff_iff.mpr
  rw [decide_eq_true_eq]
  unfold Pilot.selected Pilot.byte field
  simp only [List.getElem?_take, List.getElem?_drop]
  rw [ite_eq_left (by omega : i % 32 / 8 < 4)]
  have offset : 78 + 4 * (i / 32) + i % 32 / 8 = 78 + i / 8 := by omega
  have bitIndex : i % 32 % 8 = i % 8 := by omega
  rw [offset, bitIndex]

theorem marked_order (raw : Bytes) (fields : RustDecode.Fields) (size : raw.length = 238)
    (parsed : Matches raw fields) (n : Nat) (cap : n ≤ 1024) :
    marked fields.bitmap 0 n = (List.range n).filter (fun i => decide (Pilot.selected raw i)) := by
  rw [marked, Nat.sub_zero, ← List.range_eq_range']
  apply List.filter_congr
  intro i member
  exact bitmap_selected raw fields size parsed i (by have := List.mem_range.mp member; omega)

end NamedRoster.Decode
