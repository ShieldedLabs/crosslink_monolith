module
public import NativeDecode
public import NativeTapeWords

/-! Byte correspondence for the native vote identity and integer fields.
The derive-key primitive is the application model, with its arguments taken
from the translated implementation. -/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec
set_option maxHeartbeats 1200000

theorem le16 (word : U16) :
    bytes (core.num.U16.to_le_bytes word).to_slice = littleEndian 2 word.val := by
  let a := core.num.U16.to_le_bytes word
  have size : (bytes a.to_slice).length = 2 := by simp
  have read : (core.num.U16.from_le_bytes a).val = word.val := by
    have enc := core.num.U16.to_le_bytes.step_spec word
    have dec := core.num.U16.from_le_bytes.step_spec a
    simp only [lift,spec_ok] at enc dec
    have hv := congrArg BitVec.toNat dec
    simp only [BitVec.toNat_cast] at hv
    change (core.num.U16.from_le_bytes a).bv.toNat = word.bv.toNat
    rw [hv]
    have bytes' : a.val.map U8.bv = word.bv.toLEBytes := by
      change a.val = _ at enc
      simp [enc,List.map_map,Function.comp_def]
    rw [bytes',BitVec.fromLEBytes_toLEBytes (by decide)]
    simp
  have eq := congrArg Subtype.val ((unsigned 2).apply_symm_apply ⟨bytes a.to_slice,size⟩)
  change littleEndian 2 (RosterSpec.le (bytes a.to_slice)) = bytes a.to_slice at eq
  rw [← ReaderDecode.le16 a,read] at eq
  exact eq.symm

theorem le32 (word : U32) :
    bytes (core.num.U32.to_le_bytes word).to_slice = littleEndian 4 word.val := by
  let a := core.num.U32.to_le_bytes word
  have size : (bytes a.to_slice).length = 4 := by simp
  have read : (core.num.U32.from_le_bytes a).val = word.val := by
    have enc := core.num.U32.to_le_bytes.step_spec word
    have dec := core.num.U32.from_le_bytes.step_spec a
    simp only [lift,spec_ok] at enc dec
    have hv := congrArg BitVec.toNat dec
    simp only [BitVec.toNat_cast] at hv
    change (core.num.U32.from_le_bytes a).bv.toNat = word.bv.toNat
    rw [hv]
    have bytes' : a.val.map U8.bv = word.bv.toLEBytes := by
      change a.val = _ at enc
      simp [enc,List.map_map,Function.comp_def]
    rw [bytes',BitVec.fromLEBytes_toLEBytes (by decide)]
    simp
  have eq := congrArg Subtype.val ((unsigned 4).apply_symm_apply ⟨bytes a.to_slice,size⟩)
  change littleEndian 4 (RosterSpec.le (bytes a.to_slice)) = bytes a.to_slice at eq
  rw [← ReaderDecode.le32 a,read] at eq
  exact eq.symm

end Compact.Portable.NativeInstance
