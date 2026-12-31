module
public import NativeTapeHash
public import ReaderDecode

@[expose] public section
namespace Compact.Portable.TapeBuffer
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol
set_option maxHeartbeats 1000000

theorem native_le_bytes (word : U64) :
    bytes (core.num.U64.to_le_bytes word).to_slice = littleEndian 8 word.val := by
  let a := core.num.U64.to_le_bytes word
  have size : (bytes a.to_slice).length = 8 := by simp
  have read : (core.num.U64.from_le_bytes a).val = word.val := by
    have enc := core.num.U64.to_le_bytes.step_spec word
    have dec := core.num.U64.from_le_bytes.step_spec a
    simp only [lift,spec_ok] at enc dec
    have hv := congrArg BitVec.toNat dec
    simp only [BitVec.toNat_cast] at hv
    change (core.num.U64.from_le_bytes a).bv.toNat = word.bv.toNat
    rw [hv]
    have bytes' : a.val.map U8.bv = word.bv.toLEBytes := by
      change a.val = _ at enc
      simp [enc,List.map_map,Function.comp_def]
    rw [bytes',BitVec.fromLEBytes_toLEBytes (by decide)]
    simp
  have eq := congrArg Subtype.val ((unsigned 8).apply_symm_apply ⟨bytes a.to_slice,size⟩)
  change littleEndian 8 (RosterSpec.le (bytes a.to_slice)) = bytes a.to_slice at eq
  rw [← ReaderDecode.le64 a,read] at eq
  exact eq.symm

theorem put_word (data : Root) (start : Usize) (word : U64) (room : start.val+8 ≤ 32) :
    RustRoster.verifier_put_word data start word ⦃ out =>
      rootBytes out = (rootBytes data).take start.val ++ littleEndian 8 word.val ++
        (rootBytes data).drop (start.val+8) ⦄ := by
  unfold RustRoster.verifier_put_word
  step as ⟨s,writeback,seq,wb⟩
  step as ⟨left,tail,joinHead,hlen,tlen,hleft,htail,backHead⟩
  step as ⟨dst,last,joinTail,dlen,llen,hdst,hlast,backTail⟩
  simp only [lift,bind_ok]
  let a := core.num.U64.to_le_bytes word
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst a.to_slice (by scalar_tac))
  intro out eq
  have width : a.to_slice.val.length = 8 := by simp [a]
  have all := backTail a.to_slice last width llen
  have both := backHead left (joinTail (a.to_slice,last)) hlen (all.2.trans tlen)
  have len : (joinHead (left,joinTail (a.to_slice,last))).val.length = (32#usize).val := by scalar_tac
  rw [spec_ok]
  simp only [eq,rootBytes,wb,Aeneas.Std.Array.from_slice_val _ _ len,both.1,all.1,seq,
    hleft,hlast,htail,List.drop_drop,List.map_append,List.map_take,List.map_drop,List.append_assoc]
  have wordBytes := native_le_bytes word
  simp only [bytes] at wordBytes
  rw [wordBytes]

theorem get_word (data : Root) (start : Usize) (room : start.val+8 ≤ 32) :
    RustRoster.verifier_get_word data start ⦃ out =>
      out.val = low 8 ((rootBytes data).drop start.val) ⦄ := by
  unfold RustRoster.verifier_get_word
  step as ⟨s,source⟩
  step as ⟨_,tail,hlen,tlen,_,htail⟩
  step as ⟨word,_,wlen,_,hword,_⟩
  step as ⟨dst,writeback,deq,wb⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 dst word (by scalar_tac))
  intro out eq
  rw [spec_ok,ReaderDecode.le64,wb]
  have size : out.val.length = (8#usize).val := by rw [eq]; exact wlen
  have actualSize : word.val.length = (8#usize).val := by rw [← eq]; exact size
  simp only [bytes,Array.val_to_slice,eq,Aeneas.Std.Array.from_slice_val _ _ actualSize,
    hword,htail,source,rootBytes,List.map_take,List.map_drop,low]


theorem native_slot (a b c tag : U64) :
    RustRoster.verifier_slot a b c tag ⦃ out =>
      rootBytes out = littleEndian 8 a.val ++ littleEndian 8 b.val ++
        littleEndian 8 c.val ++ littleEndian 8 tag.val ⦄ := by
  unfold RustRoster.verifier_slot
  apply spec_bind (put_word _ 0#usize a (by decide))
  intro x hx
  apply spec_bind (put_word x 8#usize b (by decide))
  intro y hy
  apply spec_bind (put_word y 16#usize c (by decide))
  intro z hz
  apply spec_mono (put_word z 24#usize tag (by decide))
  intro out ho
  rw [ho,hz,hy,hx]
  simp [rootBytes,Array.repeat_val,List.take_append,List.drop_append,List.take_replicate,
    List.drop_replicate,List.map_replicate,List.append_assoc]
  rw [List.take_of_length_le (by simp : (littleEndian 8 a.val).length ≤ 16),
    List.take_of_length_le (by simp : (littleEndian 8 a.val).length ≤ 24),
    List.take_of_length_le (by simp : (littleEndian 8 b.val).length ≤ 16)]

theorem native_words (data : Root) :
    RustRoster.verifier_words data ⦃ out =>
      out.val.map (fun n : U64 => n.val) =
        [low 8 (rootBytes data), low 8 ((rootBytes data).drop 8),
          low 8 ((rootBytes data).drop 16), low 8 ((rootBytes data).drop 24)] ⦄ := by
  unfold RustRoster.verifier_words
  apply spec_bind (get_word data 0#usize (by decide))
  intro a ha
  apply spec_bind (get_word data 8#usize (by decide))
  intro b hb
  apply spec_bind (get_word data 16#usize (by decide))
  intro c hc
  apply spec_bind (get_word data 24#usize (by decide))
  intro d hd
  simp [spec_ok,ha,hb,hc,hd,Aeneas.Std.Array.make,Array.from_val]

end Compact.Portable.TapeBuffer
