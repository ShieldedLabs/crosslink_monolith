module
public import NativeLeafHash
public import NativeTapeWords

/-! Every translated K word is serialized in little-endian order.
    For v5 leaves, the exact native vector loop and portable hash entry
    point fit their checked byte and word limits. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustNonce RustPilot
open FlatSpec MerkleFrontier

set_option maxHeartbeats 800000

theorem serialize_word (k : field.K) :
    bytes (core.num.U64.to_le_bytes k).to_slice = littleEndian 8 k.val :=
  TapeBuffer.native_le_bytes k

theorem k_bytes (k : field.K) :
    field.K.to_bytes k ⦃ out => bytes out.to_slice = littleEndian 8 k.val ⦄ := by
  rw [field.K.to_bytes,spec_ok]
  exact serialize_word k

theorem serialize_leaf (leaf : Leaf) (cap : leaf.deref.val.length ≤ 64) :
    merkle.leaf_bytes leaf.deref ⦃ out =>
      bytes out.deref = encodeWords (values leaf) ⦄ := by
  have enough : 8 * leaf.deref.val.length ≤ Usize.max := by scalar_tac
  apply spec_mono (leaf_bytes leaf.deref enough)
  intro out eq
  rw [eq,alloc.vec.Vec.deref,Slice.from_val]
  rfl

theorem v5_leaf (leaf : Leaf) (cap : leaf.deref.val.length ≤ 64) :
    merkle.hash_leaf leaf.deref ⦃ d =>
      bytes d.to_slice = FlatProtocol.Hash.hash "WHIR/leaf" (encodeWords (values leaf)) ⦄ := by
  apply spec_mono (native_leaf leaf.deref (cap.trans (by decide)))
  intro d eq
  rw [eq,alloc.vec.Vec.deref,Slice.from_val]
  rfl

end Compact.Portable.ReaderLeaves
