module
public import MerkleSearchOrder
public import ReaderNonceSteps

/-! Actual indexed binary search in Transcript. The whole interval is
    proved to stay inside the slice and a present key cannot hit the
    post-loop assertion or out-of-bounds lookup. -/
@[expose] public section
namespace Compact.Portable.ReaderSearch
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce

set_option maxHeartbeats 1000000

def labels {α : Type} (xs : List (U64 × α)) := xs.map (fun x => x.1.val)
def expose {α β : Type} (decode : α → β) (xs : List (U64 × α)) :=
  xs.map (fun x => (x.1.val,decode x.2))

theorem labels_eq {α β : Type} (decode : α → β) (xs : List (U64 × α)) :
    labels xs = (expose decode xs).map Prod.fst := by simp [labels,expose,Function.comp_def]

theorem loop {α : Type} (nodes : Slice (U64 × α)) (index : U64)
    (order : (labels nodes.val).Pairwise (· < ·))
    (j : Nat) (hj : j < nodes.val.length) (key : nodes.val[j].1 = index)
    (n : Nat) (lo hi : Usize) (left : lo.val ≤ j) (right : j ≤ hi.val)
    (size : hi.val ≤ nodes.val.length) (span : hi.val - lo.val ≤ n) :
    transcript.Transcript.merkle_find_loop nodes index lo hi ⦃ p => p.val = j ⦄ := by
  induction n generalizing lo hi with
  | zero =>
    have stop : ¬lo < hi := by scalar_tac
    rw [transcript.Transcript.merkle_find_loop,ite_eq_right stop,spec_ok]
    omega
  | succ n ih =>
    rw [transcript.Transcript.merkle_find_loop]
    by_cases next : lo < hi
    · have lt : lo.val < hi.val := next
      obtain ⟨delta,sub,hd,_⟩ := found (Usize.sub_spec lt.le)
      obtain ⟨half,div,hh⟩ := found (Usize.div_spec delta (by decide : (2#usize).val ≠ 0))
      have pair := middle _ _ lt
      rw [hd,show (2#usize).val = 2 by rfl] at hh
      obtain ⟨mid,add,hm⟩ := found (Usize.add_spec (by rw [hh]; scalar_tac :
        lo.val + half.val ≤ Usize.max))
      have inside : mid.val < nodes.val.length := by omega
      obtain ⟨⟨i,x⟩,read,entry⟩ := found (Slice.index_usize_spec nodes mid inside)
      have cmp : i < index ↔ mid.val < j := by
        have ord := before (labels nodes.val) order mid.val j
          (by simpa [labels]) (by simpa [labels])
        simp only [labels,List.getElem_map,←entry,key] at ord
        exact ord
      simp only [next,ite_true,sub,bind_ok,div,add,read,uncurry_apply_pair]
      by_cases small : i < index
      · have le := cmp.mp small
        have room : mid.val + (1#usize).val ≤ Usize.max :=
          Nat.le_trans inside nodes.property
        obtain ⟨a,inc,ha⟩ := found (Usize.add_spec room)
        rw [ite_eq_left small,inc,bind_ok]
        rw [show (1#usize).val = 1 by rfl] at ha
        exact ih a hi (by omega) right size (by omega)
      · have ge := mt cmp.mpr small
        rw [ite_eq_right small]
        exact ih lo mid left (by omega) (by omega) (by omega)
    · rw [ite_eq_right next,spec_ok]
      have ge : ¬lo.val < hi.val := next
      omega

theorem find {α : Type} (nodes : Slice (U64 × α)) (index : U64)
    (order : (labels nodes.val).Pairwise (· < ·)) (mem : index.val ∈ labels nodes.val) :
    transcript.Transcript.merkle_find nodes index ⦃ x => (index,x) ∈ nodes.val ⦄ := by
  obtain ⟨j,bound,foundKey⟩ := List.mem_iff_getElem.mp mem
  simp only [labels,List.length_map,List.getElem_map] at bound foundKey
  have key := UScalar.eq_of_val_eq foundKey
  let hi := nodes.len
  have length : hi.val = nodes.val.length := by simp [hi]
  unfold transcript.Transcript.merkle_find
  apply spec_bind (loop nodes index order j bound key hi.val 0#usize hi (Nat.zero_le _)
    (by omega) length.le (Nat.sub_le ..))
  intro p hp
  have valid : p.val < nodes.val.length := by omega
  obtain ⟨⟨i,x⟩,read,eq⟩ := found (Slice.index_usize_spec nodes p valid)
  have same : i = index := by
    have e := congrArg Prod.fst eq
    simpa only [hp,key] using e
  subst i
  simp only [read,bind_ok,uncurry_apply_pair,massert,↓reduceIte,spec_ok]
  rw [eq]
  exact List.getElem_mem valid

theorem project {α β : Type} (decode : α → β) (nodes : Slice (U64 × α)) (index : U64)
    (order : (labels nodes.val).Pairwise (· < ·)) (mem : index.val ∈ labels nodes.val) :
    transcript.Transcript.merkle_find nodes index ⦃ x =>
      (index.val,decode x) ∈ expose decode nodes.val ⦄ := by
  apply spec_mono (find _ _ order mem)
  intro x h
  exact List.mem_map.mpr ⟨(index,x),h,rfl⟩

end Compact.Portable.ReaderSearch
