module
public import NativeTapeLink
public import MerklePairs

@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce
set_option maxHeartbeats 1100000

theorem parent_wire (left right : Slice U8) (l : left.val.length = 32) (r : right.val.length = 32) :
    merkle.hash_pair left right ⦃ out =>
      bytes out.to_slice = MerkleFrontier.parentHash (bytes left ++ bytes right) ⦄ := by
  unfold merkle.hash_pair
  step as ⟨ls,backL,hlen,putL⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 ls left (by scalar_tac))
  intro ls' copiedL
  step as ⟨rs,backR,hlen',putR⟩
  apply spec_bind (core.slice.Slice.copy_from_slice.step_spec core.marker.CopyU8 rs right (by scalar_tac))
  intro rs' copiedR
  unfold compact.whir_parent
  apply spec_bind (TapeSponge.whir_parent_exact _ _)
  intro out h
  rw [spec_ok]
  have l32 : left.val.length = (32#usize).val := l
  have r32 : right.val.length = (32#usize).val := r
  simpa [bytes,rootBytes,MerkleFrontier.parentHash,putL,putR,copiedL,copiedR,
    Array.from_slice_val _ _ l32,Array.from_slice_val _ _ r32] using h

end Compact.Portable.ReaderMerkle
