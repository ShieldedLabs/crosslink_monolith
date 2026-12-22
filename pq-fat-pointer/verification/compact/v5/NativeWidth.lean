module
public import NativeCollection

/-! Length precondition for the independent leaf hashing implementation.
    It follows from checked level selection and a successful leaf fetch. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustNonce RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol MerkleFrontier
set_option maxHeartbeats 800000

theorem width_cap (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) : ReadStore.width v ≤ 64 := by
  have words := word_cap _ (ReaderLevel.signer_bounds k lo hi).2.2 v member
  rw [width_eq _ v member]
  split <;> omega

theorem leaf_cap {t u : T} {leaves : ReaderLeaves.Table} {qs : List Nat}
    (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (read : ReaderLeaves.Exit t v.words (ReadStore.width v) (v.folds == 6) qs (.Ok leaves,u)) :
    ∀ entry ∈ leaves.deref.val, entry.2.deref.val.length = ReadStore.width v ∧
      entry.2.deref.val.length ≤ 64 := by
  obtain ⟨_,_,_,_,_,_,_,bounds,_⟩ := read
  intro ⟨i,leaf⟩ mem
  have key : (i.val,ReaderLeaves.values leaf) ∈ ReaderLeaves.table leaves := by
    apply List.mem_map.mpr
    exact ⟨(i,leaf),by simpa only [alloc.vec.Vec.deref,Slice.from_val] using mem,rfl⟩
  have length := (bounds _ key).1
  simp only [ReaderLeaves.values,List.length_map] at length
  rw [alloc.vec.Vec.deref,Slice.from_val]
  exact ⟨length,length.le.trans (width_cap k lo hi v member)⟩

end Compact.Portable.ReaderOpening
