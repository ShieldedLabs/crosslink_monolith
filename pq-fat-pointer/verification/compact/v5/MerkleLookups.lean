module
public import MerkleSearch
public import MerkleLeafImage

/-! Read a shared level and an already decoded leaf by their actual keys.
    No native binary search or clone is assumed to return the right answer. -/
@[expose] public section
namespace Compact.Portable.ReaderPaths
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderSearch MerkleFrontier

set_option maxHeartbeats 1000000

abbrev Leaves := Slice ReaderLeaves.Entry
abbrev Levels := Slice ReaderMerkle.Table
abbrev Digests := alloc.vec.Vec Root

def saved (ls : Levels) : List (List Node) := ls.val.map (fun v => ReaderMerkle.nodes v.val)
def roots (ds : Digests) : List Bytes := ds.val.map rootBytes

def Covered (ls : Levels) (q : Nat) : Prop :=
  ∀ i (h : i < (saved ls).length),
    Sorted (saved ls)[i] ∧ ((q >>> i) ^^^ 1) ∈ indices (saved ls)[i]

def Stored (leaves : Leaves) (w width : Nat) (rows : List Node) (qs : List Nat) : Prop :=
  indices rows = positions qs ∧
  expose ReaderLeaves.values leaves.val = rows.map (ReaderLeaves.decoded w width)

theorem copied (v : ReaderLeaves.Leaf) :
    alloc.vec.CloneVec.clone field.K.Insts.CoreCloneClone v = ok v := by
  obtain ⟨s,eq,hs⟩ := found (Slice.clone_spec (s := v.slice)
    (clone := field.K.Insts.CoreCloneClone.clone) (by intros; rfl))
  simp [alloc.vec.CloneVec.clone,eq,← hs]

theorem leaf (src : Leaves) (q : U64) (w width : Nat) (rows : List Node) (qs : List Nat)
    (stored : Stored src w width rows qs) (mem : q.val ∈ qs) :
    transcript.Transcript.merkle_find src q ⦃ x =>
      ReaderLeaves.values x = leafWords w width (pick rows q.val) ⦄ := by
  obtain ⟨order,eq⟩ := stored
  have labelsEq : labels src.val = indices rows := by
    rw [labels_eq ReaderLeaves.values,eq]
    simp [indices,ReaderLeaves.decoded,Function.comp_def]
  have strict : (indices rows).Pairwise (· < ·) := order.symm ▸ positions_strict qs
  apply spec_mono (project ReaderLeaves.values src q (labelsEq.symm ▸ strict)
    (by rw [labelsEq,order,mem_positions]; exact mem))
  intro x h
  rw [eq] at h
  obtain ⟨⟨i,p⟩,found,same⟩ := List.mem_map.mp h
  simp only [ReaderLeaves.decoded,Prod.mk.injEq] at same
  obtain ⟨rfl,answer⟩ := same
  have nd : (indices rows).Nodup := strict.imp (fun lt => ne_of_lt lt)
  simp [pick,lookup_eq_of_mem nd found,answer]

theorem peer (v : ReaderMerkle.Table) (q : U64)
    (order : Sorted (ReaderMerkle.nodes v.val))
    (mem : q.val ∈ indices (ReaderMerkle.nodes v.val)) :
    transcript.Transcript.merkle_find v.deref q ⦃ d =>
      rootBytes d = pick (ReaderMerkle.nodes v.val) q.val ⦄ := by
  have eq : labels v.deref.val = indices (ReaderMerkle.nodes v.val) := by
    simp [labels,indices,ReaderMerkle.nodes,ReaderMerkle.node,alloc.vec.Vec.deref,Function.comp_def]
  have strict := (sorted_iff _).mp order
  apply spec_mono (project rootBytes _ _ (eq.symm ▸ strict) (eq.symm ▸ mem))
  intro d h
  have nd : (indices (ReaderMerkle.nodes v.val)).Nodup := strict.imp (fun lt => ne_of_lt lt)
  have found : (q.val,rootBytes d) ∈ ReaderMerkle.nodes v.val := by
    simpa [expose,rootBytes,ReaderMerkle.nodes,ReaderMerkle.node,alloc.vec.Vec.deref,bytes] using h
  simp [pick,lookup_eq_of_mem nd found]

theorem layer (ls : Levels) (q : U64) (i : Usize) (seen : Covered ls q.val)
    (j : U64) (shift : j.val = q.val >>> i.val)
    (h : i.val < ls.val.length)
    (limit : i.val < (siblings (saved ls) q.val).length) :
    transcript.Transcript.merkle_find ls.val[i.val].deref (j ^^^ 1#u64) ⦃ d =>
      rootBytes d = (siblings (saved ls) q.val)[i.val] ⦄ := by
  have hit := seen i.val (by simpa [saved])
  simp only [saved,List.getElem_map] at hit
  have index : (j ^^^ 1#u64).val = (q.val >>> i.val) ^^^ 1 := by
    rw [UScalar.val_xor,shift]; rfl
  apply spec_mono (peer _ _ hit.1 (index.symm ▸ hit.2))
  intro d hd
  simpa only [siblings,saved,List.getElem_map,List.getElem_zipIdx,Nat.zero_add,index] using hd

end Compact.Portable.ReaderPaths
