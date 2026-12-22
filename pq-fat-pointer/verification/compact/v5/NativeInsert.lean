module
public import NativeRank

/-! Each insertion into the native Vec adds exactly the new key or keeps
    the vector untouched. A key at the upper boundary uses Vec.push. -/
@[expose] public section
namespace Compact.Portable.ReaderOrder
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce
open ReaderLeaves NativeDistinct

set_option maxHeartbeats 1200000

def store (v : Keys) (i : Usize) (q : U64) : Result Keys :=
  if i = v.len then v.push q
  else do
    let x ← alloc.vec.Vec.index (core.slice.index.SliceIndexUsizeSlice U64) v i
    if x != q then v.insert i q else ok v

structure Stored (v : Keys) (q : U64) (out : Keys) : Prop where
  sorted : Ordered (keys out.val)
  members : ∀ x, x ∈ keys out.val ↔ x = q.val ∨ x ∈ keys v.val
  length : out.val.length ≤ v.val.length + 1

private theorem added (v out : Keys) (q : U64) (i : Usize)
    (sorted : Ordered (keys v.val)) (band : Band (keys v.val) q.val i.val i.val)
    (ne : ∀ h : i.val < (keys v.val).length, (keys v.val)[i.val] ≠ q.val)
    (eq : out.val = v.val.insertIdx i.val q) : Stored v q out := by
  have size : i.val ≤ v.val.length := by simpa [keys] using band.size
  have map : keys out.val = (keys v.val).insertIdx i.val q.val := by
    rw [eq,split_insert _ _ _ size,split_insert _ _ _ band.size]
    simp [keys,List.map_drop,List.map_take]
  constructor
  · rw [map]
    exact band.insert sorted ne
  · intro x
    rw [map]
    exact List.mem_insertIdx band.size
  · rw [eq,List.length_insertIdx_of_le_length size]

theorem insert (v : Keys) (q : U64) (i : Usize)
    (sorted : Ordered (keys v.val)) (band : Band (keys v.val) q.val i.val i.val)
    (room : v.val.length < Usize.max) :
    store v i q ⦃ out => Stored v q out ⦄ := by
  have size : i.val ≤ v.val.length := by simpa [keys] using band.size
  unfold store
  by_cases full : i = v.len
  · rw [ite_eq_left full]
    apply spec_mono (alloc.vec.Vec.push_spec v q room)
    intro out eq
    have edge : i.val = v.val.length := by simp [full]
    exact added v out q i sorted band (by simp [keys,edge])
      (by rw [edge,List.insertIdx_length_self,eq])
  · have ok : i.val < v.val.length := by
      have ne : i.val ≠ v.val.length := fun h => full (UScalar.eq_of_val_eq (by simpa using h))
      omega
    have valid : i.val < (keys v.val).length := by simpa [keys]
    obtain ⟨x,read,entry⟩ := found (alloc.vec.Vec.index_usize_spec v i ok)
    have key : (keys v.val)[i.val] = x.val := by simp [keys,entry]
    rw [ite_eq_right full,alloc.vec.Vec.index_slice_index,read,bind_ok]
    by_cases diff : x ≠ q
    · rw [ite_eq_left (bne_iff_ne.mpr diff)]
      apply spec_mono (alloc.vec.Vec.insert_spec v i q ok room)
      intro out eq
      exact added v out q i sorted band (fun _ h => diff (UScalar.eq_of_val_eq (key.symm.trans h))) eq
    · have same : x = q := Classical.byContradiction diff
      rw [same] at key
      rw [ite_eq_right (mt bne_iff_ne.mp diff),spec_ok]
      have mem : q.val ∈ keys v.val := by rw [← key]; exact List.getElem_mem valid
      refine ⟨sorted,?_,Nat.le_succ _⟩
      intro y
      exact ⟨Or.inr,fun h => h.elim (fun e => e.symm ▸ mem) id⟩

end Compact.Portable.ReaderOrder
