module
public import NativeLeafBytes
public import NativeSorted

/-! The actual native node builder hashes each padded row at its
    original position and returns exactly one digest per input row. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustNonce RustPilot ReaderNonce
open FlatSpec MerkleFrontier

set_option maxHeartbeats 1200000

def initial (r : Entry) : Node := imageOf (r.1.val,values r.2)

def Sized (width : Nat) (entry : Entry) : Prop :=
  entry.2.deref.val.length = width ∧ width ≤ 64

theorem nodes_loop (src : Slice Entry) (rest : List Entry)
    (v : ReaderMerkle.Table) (i : Usize)
    (atRow : src.val.drop i.val = rest) (size : v.val.length = i.val)
    (width : Nat) (geometry : ∀ entry ∈ rest, Sized width entry) :
    transcript.Transcript.merkle_nodes_loop src v i ⦃ out =>
      ReaderMerkle.nodes out.val = ReaderMerkle.nodes v.val ++ rest.map initial ⦄ := by
  induction rest generalizing v i with
  | nil =>
    have stop : ¬ i < src.len := by
      change ¬ i.val < src.len.val
      rw [Slice.len_val]
      exact Nat.not_lt.mpr (List.drop_eq_nil_iff.mp atRow)
    rw [transcript.Transcript.merkle_nodes_loop,ite_eq_right stop,spec_ok]
    simp
  | cons r rest ih =>
    obtain ⟨index,leaf⟩ := r
    obtain ⟨lt,read,j,step,next,tail⟩ := ReaderOrder.read_item src i (index,leaf) rest atRow
    have room : v.val.length < Usize.max := by
      rw [size]
      exact Nat.lt_of_lt_of_le (show i.val < src.len.val from lt)
        (by rw [Slice.len_val]; exact src.property)
    have here := geometry (index,leaf) List.mem_cons_self
    obtain ⟨d,hash,h⟩ := found (v5_leaf leaf (here.1.le.trans here.2))
    obtain ⟨u,push,entries⟩ := found (alloc.vec.Vec.push_spec v (index,d) room)
    rw [transcript.Transcript.merkle_nodes_loop]
    simp only [lt,ite_true,read,bind_ok,uncurry_apply_pair,hash,push,step]
    apply spec_mono (ih u j tail (by simp [entries,next,size])
      (fun r h => geometry r (List.mem_cons_of_mem _ h)))
    intro out eq
    rw [eq,entries]
    simp [ReaderMerkle.nodes,ReaderMerkle.node,initial,imageOf,wire,h]

theorem nodes (src : Table) (width : Nat)
    (geometry : ∀ entry ∈ src.deref.val, Sized width entry) :
    transcript.Transcript.merkle_nodes src.deref ⦃ out =>
      ReaderMerkle.nodes out.val = (table src).map imageOf ∧
      out.val.length = src.val.length ⦄ := by
  let start := alloc.vec.Vec.with_capacity ReaderMerkle.Entry src.deref.len
  have empty : start.val = [] := rfl
  unfold transcript.Transcript.merkle_nodes
  apply spec_mono (nodes_loop src.deref src.val start 0#usize
    (by simp [alloc.vec.Vec.deref]) (by simp [empty]) width
    (by simpa only [alloc.vec.Vec.deref,Slice.from_val] using geometry))
  intro out eq
  rw [empty] at eq
  have n := congrArg List.length eq
  refine ⟨?_,by simpa [ReaderMerkle.nodes] using n⟩
  rw [table,List.map_map]
  change ReaderMerkle.nodes out.val = src.val.map initial
  simpa [ReaderMerkle.nodes] using eq

end Compact.Portable.ReaderLeaves
