module
public import MerkleLookups

/-! Each sibling is selected from the level saved at exactly that height.
    The original query remains the leaf label, even for repeated queries. -/
@[expose] public section
namespace Compact.Portable.ReaderPaths
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce MerkleFrontier

set_option maxHeartbeats 1100000
set_option maxRecDepth 2048

def view (p : merkle.MerklePath) : MerkleFrontier.Path :=
  ⟨p.leaf_index.val,ReaderLeaves.values p.leaf,roots p.siblings⟩

def answer (w width : Nat) (rows : List Node) (ls : Levels) (q : Nat) : MerkleFrontier.Path :=
  ⟨q,leafWords w width (pick rows q),siblings (saved ls) q⟩

theorem siblings_loop (q : U64) (ls : Levels) (depth : ls.val.length ≤ 64)
    (seen : Covered ls q.val) (n : Nat) (i : Usize) (ds : Digests)
    (left : i.val + n = ls.val.length) (size : ds.val.length = i.val)
    (prior : roots ds = (siblings (saved ls) q.val).take i.val) :
    transcript.Transcript.merkle_path_loop q ls ds i ⦃ out =>
      roots out = siblings (saved ls) q.val ⦄ := by
  have total : (siblings (saved ls) q.val).length = ls.val.length := by
    simp [siblings_length,saved]
  induction n generalizing i ds with
  | zero =>
    have stop : ¬ i < ls.len := by scalar_tac
    rw [transcript.Transcript.merkle_path_loop,ite_eq_right stop,spec_ok,prior]
    exact List.take_of_length_le (by omega)
  | succ n ih =>
    have lt : i < ls.len := by scalar_tac
    have h : i.val < ls.val.length := by omega
    have hh : i.val < (siblings (saved ls) q.val).length := by omega
    obtain ⟨v,read,rfl⟩ := found (Slice.index_usize_spec ls i h)
    obtain ⟨j,shift,hj,_⟩ := found (U64.ShiftRight_spec q i (by omega))
    obtain ⟨d,call,hd⟩ := found (layer ls q i seen j hj h hh)
    obtain ⟨next,push,entries⟩ := found (alloc.vec.Vec.push_spec ds d (by scalar_tac))
    obtain ⟨k,inc,hk⟩ := found (Usize.add_spec
      (by exact Nat.le_trans h ls.property : i.val + (1#usize).val ≤ Usize.max))
    rw [show (1#usize).val = 1 by rfl] at hk
    rw [transcript.Transcript.merkle_path_loop]
    simp only [lt,ite_true,read,bind_ok,shift,lift,call,push,inc]
    apply ih k next (by omega) (by simp [entries,size,hk])
    rw [hk,List.take_succ_eq_append_getElem hh,← prior,← hd]
    simp [roots,entries]

theorem path (leaves : Leaves) (ls : Levels) (q : U64) (w width : Nat)
    (rows : List Node) (qs : List Nat) (stored : Stored leaves w width rows qs)
    (mem : q.val ∈ qs) (depth : ls.val.length ≤ 64) (seen : Covered ls q.val) :
    transcript.Transcript.merkle_path q leaves ls ⦃ p =>
      view p = answer w width rows ls q.val ⦄ := by
  obtain ⟨v,read,decoded⟩ := found (leaf leaves q w width rows qs stored mem)
  rw [transcript.Transcript.merkle_path,read,bind_ok,copied,bind_ok]
  apply spec_bind (siblings_loop q ls depth seen ls.val.length 0#usize _
    (by simp) rfl (by simp [roots,alloc.vec.Vec.with_capacity,alloc.vec.Vec.new]))
  intro ds eq
  rw [spec_ok]
  simp [view,answer,eq,decoded]

end Compact.Portable.ReaderPaths
