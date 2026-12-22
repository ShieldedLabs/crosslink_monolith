module
public import NativeInsert
public import MerkleShape

/-! Native binary insertion and the independent mergeSort/eraseDups
    return identical lists for every query slice, including duplicates. -/
@[expose] public section
namespace Compact.Portable.ReaderOrder
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce
open ReaderLeaves NativeDistinct MerkleFrontier

set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

theorem read_item {α : Type} (src : Slice α) (i : Usize) (x : α) (rest : List α)
    (eq : src.val.drop i.val = x :: rest) :
    i < src.len ∧ src.index_usize i = ok x ∧
      ∃ j : Usize, (i + 1#usize) = ok j ∧ j.val = i.val + 1 ∧ src.val.drop j.val = rest := by
  have bound : i.val < src.val.length := by
    have len := congrArg List.length eq
    rw [List.length_drop,List.length_cons] at len
    omega
  have one : i < src.len := by
    change i.val < src.len.val
    simpa using bound
  obtain ⟨val,read,entry⟩ := found (Slice.index_usize_spec src i bound)
  obtain ⟨j,suc,n⟩ := found (Usize.add_spec
    (by exact Nat.le_trans bound src.property : i.val + (1#usize).val ≤ Usize.max))
  have head := congrArg (fun xs => xs[0]?) eq
  simp only [List.getElem?_drop,Nat.add_zero,List.getElem?_eq_getElem bound,
    List.getElem?_cons_zero,Option.some.injEq] at head
  refine ⟨one,?_,j,suc,n,?_⟩
  · rw [read,entry,head]
  · rw [n,←List.drop_drop,eq]
    rfl

theorem positions_loop (src : Slice U64) (rest : List U64) (v : Keys) (i : Usize)
    (atKey : src.val.drop i.val = rest)
    (sorted : Ordered (keys v.val)) (size : v.val.length ≤ i.val) :
    transcript.Transcript.merkle_positions_loop src v i ⦃ out =>
      Ordered (keys out.val) ∧
      (∀ x, x ∈ keys out.val ↔ x ∈ keys v.val ∨ x ∈ keys rest) ⦄ := by
  induction rest generalizing v i with
  | nil =>
    have stop : ¬ i < src.len := by
      change ¬ i.val < src.len.val
      rw [Slice.len_val]
      exact Nat.not_lt.mpr (List.drop_eq_nil_iff.mp atKey)
    rw [transcript.Transcript.merkle_positions_loop,ite_eq_right stop,spec_ok]
    exact ⟨sorted,by simp [keys]⟩
  | cons q rest ih =>
    obtain ⟨lt,read,j,step,next,tail⟩ := read_item src i q rest atKey
    have room : v.val.length < Usize.max :=
      Nat.lt_of_le_of_lt size (Nat.lt_of_lt_of_le (show i.val < src.len.val from lt) (by rw [Slice.len_val]; exact src.property))
    obtain ⟨p,pos,band⟩ := found (rank v.deref q (by
      simpa only [alloc.vec.Vec.deref,Slice.from_val] using sorted))
    simp only [alloc.vec.Vec.deref,Slice.from_val] at band
    rw [transcript.Transcript.merkle_positions_loop]
    simp only [lt,ite_true,read,bind_ok,pos]
    apply spec_bind (insert v q p sorted band room)
    intro u update
    rw [step,bind_ok]
    have sz : u.val.length ≤ j.val := by
      rw [next]
      exact Nat.le_trans update.length (Nat.succ_le_succ size)
    apply spec_mono (ih u j tail update.sorted sz)
    rintro out ⟨order,mem⟩
    refine ⟨order,fun x => ?_⟩
    rw [mem,update.members]
    simp only [keys,List.map_cons,List.mem_cons]
    exact or_assoc.trans (or_left_comm ..)

theorem native_sort (queries : Slice U64) :
    transcript.Transcript.merkle_positions queries ⦃ out =>
      keys out.val = positions (keys queries.val) ⦄ := by
  unfold transcript.Transcript.merkle_positions
  let start := alloc.vec.Vec.with_capacity U64 queries.len
  have empty : start.val = [] := rfl
  apply spec_mono (positions_loop queries queries.val start 0#usize rfl
    (by simp [empty,Ordered,keys]) (by simp [empty]))
  rintro out ⟨order,mem⟩
  apply canonical order (positions_strict _)
  intro x
  rw [mem,mem_positions,empty]
  simp [keys]

end Compact.Portable.ReaderOrder
