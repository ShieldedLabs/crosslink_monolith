module
public import FlatProtocol

/-! Observable fields of the native verifier's MerklePath. Each occurrence
    retains its own query position, the whole zero-prefixed leaf as words,
    and the sibling digests in bottom-up order. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier

structure Path where
  leafIndex : Nat
  leaf : List Nat
  siblings : List FlatSpec.Bytes

end Compact.Portable.MerkleFrontier
