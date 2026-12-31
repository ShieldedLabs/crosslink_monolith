module
public import MerkleRecord

/-! Reuse the leaf fetch and shared-level history. The binary search
    preconditions follow from those inputs for each original occurrence.
    The outer driver still owes the history and its root comparison. -/
@[expose] public section
namespace Compact.Portable.ReaderPaths
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce MerkleFrontier

set_option maxHeartbeats 1100000

theorem collected {t u : T} {w width : Nat} {qs : List Nat}
    {leaves : ReaderLeaves.Table} {rows : List Node}
    (ok : ReaderLeaves.Collected t w width (positions qs) [] (.Ok leaves,u))
    (fetched : (ReaderLeaves.pull w (positions qs)).run (bytes t.proof) = some (rows,bytes u.proof)) :
    Stored leaves.deref w width rows qs ∧ ∀ r ∈ rows, r.2.length = 8*w := by
  simp only [ReaderLeaves.Collected] at ok
  obtain ⟨_,_,_,_,table,read,order,sizes,same⟩ := ok
  have eq : table = rows := congrArg Prod.fst (Option.some.inj (read.symm.trans fetched))
  subst table
  rw [List.nil_append] at same
  refine ⟨⟨order,?_⟩,sizes⟩
  simpa only [ReaderSearch.expose,ReaderLeaves.table,alloc.vec.Vec.deref, Slice.from_val] using same

theorem visits (ls : Levels) (rows top : List Node) (qs : List Nat)
    (d w width : Nat) (keys : indices rows = positions qs)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^d)
    (h : History parentHash d (rows.map (leafHash w width)) top (saved ls)) :
    ls.val.length = d ∧ ∀ q ∈ qs, Covered ls q := by
  have labels : indices (rows.map (leafHash w width)) = positions qs := by
    simpa [indices,leafHash,Function.comp_def] using keys
  have start := selected labels nonempty inside
  refine ⟨by simpa [saved] using history_length h,?_⟩
  intro q hq i hi
  exact covered h start q (by rw [labels,mem_positions]; exact hq) i hi

def payload (w width : Nat) (rows : Rows) : List Bytes :=
  (returned rows).map fun words => encodeWords (words.drop (width-w))

/-- No prior promise that any binary search returns a hit. A successful
    leaf fetch and the matching level history suffice. The final frontier
    is arbitrary, so this also applies to unchecked recording. -/
theorem supported (t u current : T) (queries : Slice U64) (leaves : ReaderLeaves.Table)
    (ls : Levels) (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (width : Nat)
    (qs : List Nat) (rows top : List Node)
    (source : ReaderLeaves.keys queries.val = qs)
    (count : qs.length = v.count) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (ok : ReaderLeaves.Collected t v.words width (positions qs) [] (.Ok leaves,u))
    (fetched : (ReaderLeaves.pull v.words (positions qs)).run (bytes t.proof) =
      some (rows,bytes u.proof))
    (h : History parentHash v.depth (rows.map (leafHash v.words width)) top (saved ls))
    (room : current.read.openings.val.length < Usize.max) :
    transcript.Transcript.merkle_paths current queries leaves.deref ls ⦃ out =>
      Write current (paths v.words width rows (saved ls) qs) out ∧
      payload v.words width out.1 = qs.map (pick rows) ⦄ := by
  have small := (ReaderLevel.signer_bounds k lo hi).1.2
  obtain ⟨_,depth,pos,_⟩ := PositionRoute.level_bounds _ small v member
  have nonempty : qs ≠ [] := by
    intro e
    simp [e] at count
    omega
  obtain ⟨stored,sizes⟩ := collected ok fetched
  obtain ⟨size,seen⟩ := visits _ _ _ _ _ _ _ stored.1 nonempty inside h
  apply spec_mono (write current queries leaves.deref ls _ _ _ _ source stored (by omega) seen room)
  intro out result
  refine ⟨result,?_⟩
  rw [payload,result.result,List.map_map]
  exact recovered _ _ _ _ _ stored.1 sizes

end Compact.Portable.ReaderPaths
