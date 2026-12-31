module
public import MerkleNative

/-! The exact native loop consumes just the adjacent sibling when it
    matches. It never skips a nonmatching neighbor or reads a supplied
    sibling from the proof. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderTranscript MerkleFrontier

set_option maxHeartbeats 1300000
set_option maxRecDepth 2048

private theorem head_read (src : Slice Entry) (i : Usize) (x : Entry) (rest : List Entry)
    (eq : src.val.drop i.val = x :: rest) :
    i < src.len ∧ src.index_usize i = ok x ∧
      ∃ j : Usize, (i + 1#usize) = ok j ∧ src.val.drop j.val = rest := by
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
  refine ⟨one,?_,j,suc,?_⟩
  · rw [read,entry,head]
  · rw [n,←List.drop_drop,eq]
    rfl

private theorem done (src : Slice Entry) (i : Usize) (eq : src.val.drop i.val = []) :
    ¬ i < src.len := by
  change ¬ i.val < src.len.val
  rw [Slice.len_val]
  exact Nat.not_lt.mpr (List.drop_eq_nil_iff.mp eq)

private theorem one_step (t : T) (src : Slice Entry) (v : Table) (i j : Usize)
    (index : U64) (value : hash.Digest)
    (lt : i < src.len) (read : src.index_usize i = ok (index,value))
    (suc : (i + 1#usize) = ok j) :
    transcript.Transcript.merkle_level_loop t src v i = (do
      if j < src.len then
        let (q,b) ← src.index_usize j
        if q = (index ^^^ 1#u64) then
          let k ← j + 1#usize
          advance t src v k index value b
        else missing t src v j index value
      else missing t src v j index value) := by
  rw [transcript.Transcript.merkle_level_loop]
  simp only [lt,ite_true,read,bind_ok,suc,lift]
  rfl

/-- No sorting or uniqueness assumption is needed here. The only bound
    is the number of words available for this output vector. -/
theorem loop_scan (src : Slice Entry) (i : Usize) (rest : List Entry) (n : Nat)
    (eq : src.val.drop i.val = rest) (room : n + 2*rest.length ≤ Usize.max) :
    Resume src i n (scan (nodes rest)) := by
  intro t v size
  match rest with
  | [] =>
    rw [transcript.Transcript.merkle_level_loop]
    simp only [done src i eq,ite_false,erase,bind_ok,output,nodes,List.map_nil,scan,replay]
  | [(index,value)] =>
    obtain ⟨lt,read,j,suc,tail⟩ := head_read src i _ _ eq
    rw [one_step t src v i j index value lt read suc,ite_eq_right (done src j tail)]
    rw [show nodes [(index,value)] = [(index.val,bytes value.to_slice)] by rfl,scan]
    have enough : v.val.length + 2 ≤ Usize.max := by simpa [size] using room
    exact missing_step t src v j index value _ enough
      (loop_scan src j [] _ tail (by simpa))
  | (index,value)::(q,b)::tail =>
    obtain ⟨lt,read,j,suc,restEq⟩ := head_read src i _ _ eq
    obtain ⟨lt',read',k,suc',tailEq⟩ := head_read src j _ _ restEq
    rw [one_step t src v i j index value lt read suc,ite_eq_left lt',
      read',bind_ok]
    simp only [uncurry_apply_pair]
    rw [show nodes ((index,value)::(q,b)::tail) =
          (index.val,bytes value.to_slice)::(q.val,bytes b.to_slice)::nodes tail by rfl,scan]
    simp only [List.length_cons] at room
    have enough : v.val.length + 2 ≤ Usize.max := by omega
    have check : q = index ^^^ 1#u64 ↔ (q.val == (index.val ^^^ 1)) = true := by
      rw [UScalar.eq_equiv,UScalar.val_xor,beq_iff_eq]
      rfl
    by_cases same : q = index ^^^ 1#u64
    · rw [ite_eq_left same,ite_eq_left (check.mp same),suc',bind_ok]
      exact known_step t src v k index value b _ enough
        (loop_scan src k tail _ tailEq (by omega))
    · rw [ite_eq_right same,ite_eq_right (mt check.mpr same)]
      exact missing_step t src v j index value _ enough
        (loop_scan src j ((q,b)::tail) _ restEq (by rw [List.length_cons]; omega))
termination_by rest.length
decreasing_by all_goals simp

theorem level_scan (t : T) (src : Slice Entry) (room : 2*src.val.length ≤ Usize.max) :
    erase (transcript.Transcript.merkle_level t src) = replay (scan (nodes src.val)) t [] := by
  obtain ⟨cap,eq,_⟩ := found (Usize.mul_spec
      (by simpa using room : (2#usize).val * src.len.val ≤ Usize.max))
  rw [transcript.Transcript.merkle_level,eq,bind_ok]
  exact loop_scan src 0#usize src.val 0 (by rfl) (by simpa using room)
    t (alloc.vec.Vec.with_capacity Entry cap) rfl

end Compact.Portable.ReaderMerkle
