module
public import MerkleParents

/-! The translated parent reduction with the independent hash model.
    Native correspondence of the external BLAKE3 call is still separate. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce MerkleFrontier
set_option maxHeartbeats 1400000

theorem parent_digest (a b : hash.Digest) :
    merkle.hash_pair a.to_slice b.to_slice ⦃ out =>
      bytes out.to_slice = parentHash (bytes a.to_slice ++ bytes b.to_slice) ⦄ := by
  simp [merkle.hash_pair,parentHash,spec_ok,bytes,Array.val_to_slice,Array.from_val,Function.comp_def]

private theorem parent_loop (paired : Slice Entry) (parents : Table) (i : Usize)
    (ps : List Branch) (remain : nodes (paired.val.drop i.val) = ps.flatMap entries)
    (endIndex : i.val + 2*ps.length = paired.val.length)
    (space : parents.val.length + ps.length ≤ Usize.max) :
    transcript.Transcript.merkle_parent_nodes_loop paired parents i ⦃ out =>
      nodes out.val = nodes parents.val ++ ps.map (compress parentHash) ⦄ := by
  induction ps generalizing i parents with
  | nil =>
    have stop : ¬ i < paired.len := by simp at endIndex; scalar_tac
    simp [transcript.Transcript.merkle_parent_nodes_loop,stop,spec_ok]
  | cons p ps ih =>
    simp only [List.length_cons] at endIndex space
    have fits : i.val < paired.val.length := by omega
    have first : i < paired.len := fits
    rw [transcript.Transcript.merkle_parent_nodes_loop,ite_eq_left first]
    apply spec_bind (Slice.index_usize_spec paired i fits)
    rintro ⟨q,a⟩ readA
    step as ⟨next,nextEq⟩
    have fits2 : next.val < paired.val.length := by omega
    apply spec_bind (Slice.index_usize_spec paired next fits2)
    rintro ⟨_,b⟩ readB
    have vA := congrArg (fun xs => xs[0]?) remain
    have vB := congrArg (fun xs => xs[1]?) remain
    have eqA : node (q,a) = (2*p.index,p.left) := by
      simpa [nodes,entries,List.getElem?_map,List.getElem?_drop,
        List.getElem?_eq_getElem fits,← readA] using vA
    have eqB : bytes b.to_slice = p.right := by
      have eq : i.val+1 = next.val := nextEq.symm
      simp [nodes,entries,List.getElem?_map,List.getElem?_drop,eq,
        List.getElem?_eq_getElem fits2,← readB,node] at vB
      exact vB.2
    obtain ⟨j,shift,hj,_⟩ := found (U64.ShiftRight_IScalar_spec q 1#i32 (by decide) (by decide))
    simp only [shift,bind_ok,lift]
    apply spec_bind (parent_digest a b)
    intro z hz
    apply spec_bind (alloc.vec.Vec.push_spec parents (j,z) (by omega))
    intro acc added
    step as ⟨endPair,last⟩
    have rest : nodes (paired.val.drop endPair.val) = ps.flatMap entries := by
      have tail := congrArg (List.drop 2) remain
      simpa [nodes,← List.map_drop,List.drop_drop,entries,last] using tail
    apply spec_mono (ih acc endPair rest (by omega) (by rw [added]; simp; omega))
    intro result eq
    have low : q.val = 2*p.index := congrArg Prod.fst eqA
    have index : j.val = p.index := by
      rw [hj,low,Nat.shiftRight_eq_div_pow,show (1#i32).toNat = 1 from rfl]
      omega
    have left : bytes a.to_slice = p.left := congrArg Prod.snd eqA
    rw [eq,added]
    simp [nodes,node,index,hz,left,eqB,compress,List.append_assoc]


/-- A complete pair table yields one ordered parent for every two rows. -/
theorem native_parents (paired : Slice Entry) (ps : List Branch)
    (represented : nodes paired.val = ps.flatMap entries) :
    transcript.Transcript.merkle_parent_nodes paired ⦃ out =>
      nodes out.val = ps.map (compress parentHash) ∧ out.val.length = ps.length ⦄ := by
  have size : paired.val.length = 2*ps.length := by
    have eq := congrArg List.length represented
    simp only [nodes,List.length_map,(reduced parentHash ps).2] at eq
    exact eq
  unfold transcript.Transcript.merkle_parent_nodes
  step as ⟨cap,hcap⟩
  have run := parent_loop paired (alloc.vec.Vec.with_capacity Entry cap) 0#usize ps
    (by simpa using represented) (by simpa using size.symm) (by
      simp only [alloc.vec.Vec.with_capacity,alloc.vec.Vec.new,alloc.vec.Vec.from_val,List.length_nil,Nat.zero_add]
      have bound : paired.val.length ≤ Usize.max := paired.property
      omega)
  apply spec_mono run
  intro out h
  have e : nodes out.val = ps.map (compress parentHash) := by simpa [nodes,alloc.vec.Vec.with_capacity,alloc.vec.Vec.new] using h
  refine ⟨e,?_⟩
  simpa [nodes] using congrArg List.length e

end Compact.Portable.ReaderMerkle
