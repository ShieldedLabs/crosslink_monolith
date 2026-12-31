module
public import MerkleAssemble

/-! Actual ordered path and result vectors, including the final append
    to Read.openings. All other transcript fields are unchanged. -/
@[expose] public section
namespace Compact.Portable.ReaderPaths
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce MerkleFrontier

set_option maxHeartbeats 1400000
set_option maxRecDepth 2048

abbrev Paths := alloc.vec.Vec merkle.MerklePath
abbrev Rows := alloc.vec.Vec ReaderLeaves.Leaf

def recorded (ps : Paths) := ps.val.map view
def returned (rs : Rows) := rs.val.map ReaderLeaves.values

theorem loop (queries : Slice U64) (leaves : Leaves) (ls : Levels)
    (w width : Nat) (rows : List Node) (qs : List Nat)
    (source : ReaderLeaves.keys queries.val = qs)
    (stored : Stored leaves w width rows qs)
    (depth : ls.val.length ≤ 64) (seen : ∀ q ∈ qs, Covered ls q)
    (n : Nat) (i : Usize) (ps : Paths) (rs : Rows)
    (left : i.val + n = queries.val.length) (count : ps.val.length = i.val)
    (prior : recorded ps = (paths w width rows (saved ls) qs).take i.val)
    (same : returned rs = (recorded ps).map MerkleFrontier.Path.leaf) :
    transcript.Transcript.merkle_paths_loop queries leaves ls ps rs i ⦃ out =>
      recorded out.1 = paths w width rows (saved ls) qs ∧
      returned out.2 = (recorded out.1).map MerkleFrontier.Path.leaf ⦄ := by
  have len : qs.length = queries.val.length := by simp [←source,ReaderLeaves.keys]
  have plen : (paths w width rows (saved ls) qs).length = qs.length := by simp [paths]
  induction n generalizing i ps rs with
  | zero =>
    have stop : ¬i < queries.len := by scalar_tac
    rw [transcript.Transcript.merkle_paths_loop,ite_eq_right stop,spec_ok]
    exact ⟨prior.trans (List.take_of_length_le (by omega)),same⟩
  | succ n ih =>
    have h : i.val < queries.val.length := by omega
    have lt : i < queries.len := by scalar_tac
    have hi : i.val < qs.length := by omega
    have hp : i.val < (paths w width rows (saved ls) qs).length := by omega
    obtain ⟨q,read,hq⟩ := found (Slice.index_usize_spec queries i h)
    have eq : q.val = qs[i.val] := by
      have item := congrArg (fun xs => xs[i.val]?) source
      simpa only [ReaderLeaves.keys,List.getElem?_map,List.getElem?_eq_getElem h,
        List.getElem?_eq_getElem hi,Option.map_some,Option.some.injEq,←hq] using item
    have mem : q.val ∈ qs := eq.symm ▸ List.getElem_mem hi
    obtain ⟨p,request,reply⟩ := found (path leaves ls q w width rows qs stored mem depth (seen _ mem))
    have room : i.val + 1 ≤ Usize.max := Nat.le_trans h queries.property
    have lenRows : rs.val.length = i.val := by
      simpa [returned,recorded,count] using congrArg List.length same
    obtain ⟨rs1,pushRow,entries⟩ :=
      found (alloc.vec.Vec.push_spec rs p.leaf (by rw [lenRows]; exact room))
    obtain ⟨ps1,pushPath,more⟩ :=
      found (alloc.vec.Vec.push_spec ps p (by rw [count]; exact room))
    obtain ⟨j,inc,hj⟩ := found (Usize.add_spec (x := i) (y := 1#usize) room)
    rw [show (1#usize).val = 1 by rfl] at hj
    rw [transcript.Transcript.merkle_paths_loop]
    simp only [lt,ite_true,read,bind_ok,request,copied,pushRow,pushPath,inc]
    apply ih j ps1 rs1 (by omega) (by simp [more,count,hj])
    · rw [hj,List.take_succ_eq_append_getElem hp,← prior,path_at w width rows (saved ls) qs i.val hi]
      simp [recorded,more,reply,answer,eq]
    · unfold returned recorded at *
      simp [entries,more,same,view,Function.comp_def]

structure Write (t : T) (expected : List MerkleFrontier.Path) (out : Rows × T) : Prop where
  result : returned out.1 = expected.map MerkleFrontier.Path.leaf
  append : ∃ ps, recorded ps = expected ∧ out.2.read.openings.val = t.read.openings.val ++ [ps]
  scalars : out.2.read.scalars = t.read.scalars
  unread : out.2.proof = t.proof
  counter : out.2.path_bytes = t.path_bytes
  sponge : out.2.sponge = t.sponge
  mode : out.2.checked = t.checked

theorem write (t : T) (queries : Slice U64) (leaves : Leaves) (ls : Levels)
    (w width : Nat) (rows : List Node) (qs : List Nat)
    (source : ReaderLeaves.keys queries.val = qs)
    (stored : Stored leaves w width rows qs)
    (depth : ls.val.length ≤ 64) (seen : ∀ q ∈ qs, Covered ls q)
    (room : t.read.openings.val.length < Usize.max) :
    transcript.Transcript.merkle_paths t queries leaves ls ⦃ out =>
      Write t (paths w width rows (saved ls) qs) out ⦄ := by
  obtain ⟨⟨ps,rs⟩,build,order,correct⟩ := found (loop queries leaves ls w width rows qs
    source stored depth seen queries.val.length 0#usize
    (alloc.vec.Vec.with_capacity merkle.MerklePath queries.len)
    (alloc.vec.Vec.with_capacity ReaderLeaves.Leaf queries.len)
    (by simp) rfl rfl rfl)
  obtain ⟨v,push,entries⟩ := found (alloc.vec.Vec.push_spec t.read.openings ps room)
  rw [transcript.Transcript.merkle_paths]
  simp only [build,bind_ok,uncurry_apply_pair,push,spec_ok]
  exact ⟨correct.trans (by rw [order]),⟨ps,order,entries⟩,rfl,rfl,rfl,rfl,rfl⟩

end Compact.Portable.ReaderPaths
