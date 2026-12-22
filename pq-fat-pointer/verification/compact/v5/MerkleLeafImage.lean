module
public import MerkleLeaves

/-! Supported schedules supply the arithmetic preconditions. Relate the
    projected word table to the bytes to be hashed and every lookup result.
    The hash operation in this file is the independent specification. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce ReaderTranscript MerkleFrontier LeafSchedule

set_option maxHeartbeats 950000

def wire (a : Answer) : Node := (a.1,encodeWords a.2)
def imageOf (a : Answer) : Node := (a.1,FlatProtocol.Hash.hash "WHIR/leaf" (wire a).2)
def padRow (wide : Bool) (w : Nat) (r : Node) : Node := (r.1,padded wide w r.2)

theorem wire_exact (w width : Nat) (wide : Bool) (rows : List Node) (v : Table)
    (fit : w ≤ width) (pad : width = if wide then 64 else w)
    (sizes : ∀ r ∈ rows, r.2.length = 8*w) (eq : table v = rows.map (decoded w width)) :
    (table v).map wire = rows.map (padRow wide w) ∧
    (table v).map imageOf = rows.map (image wide w) ∧
    ∀ a ∈ table v, a.2.length = width ∧ ∀ x ∈ a.2, x < 2^64 := by
  rw [eq,List.map_map,List.map_map]
  refine ⟨?_,?_,?_⟩
  · apply List.map_congr_left
    intro r h
    simp only [Function.comp_apply,wire,decoded,padRow,
      (padded_exact _ _ _ _ (sizes r h) pad fit).2]
  · exact leafHashes wide w width rows pad fit sizes
  · intro a ha
    obtain ⟨r,h,rfl⟩ := List.mem_map.mp ha
    exact ⟨(padded_exact _ _ _ _ (sizes r h) pad fit).1,leaf_bound _ _ _⟩

/-- Every successful lookup on the actual word table gives the same
    unpadded row as the reference, including repeated occurrences. -/
theorem responses (w width : Nat) (rows : List Node) (v : Table) (qs : List Nat)
    (order : indices rows = positions qs)
    (sizes : ∀ r ∈ rows, r.2.length = 8*w) (eq : table v = rows.map (decoded w width)) :
    ∀ q ∈ qs, ∃ words, (q,words) ∈ table v ∧
      ∀ leaf, (q,leaf) ∈ table v →
        leaf = leafWords w width (pick rows q) ∧
        encodeWords (leaf.drop (width-w)) = pick rows q := by
  have strict : (indices rows).Pairwise (· < ·) := order.symm ▸ positions_strict qs
  have nd : (indices rows).Nodup := strict.imp (fun lt => ne_of_lt lt)
  intro q hq
  obtain ⟨r,h⟩ := present (q := q) (table := rows) (by rw [order,mem_positions]; exact hq)
  rw [eq]
  refine ⟨leafWords w width r,List.mem_map.mpr ⟨(q,r),h,rfl⟩,?_⟩
  intro leaf found
  obtain ⟨⟨i,p⟩,member,same⟩ := List.mem_map.mp found
  simp only [decoded,Prod.mk.injEq] at same
  obtain ⟨rfl,rfl⟩ := same
  have chosen : pick rows i = p := by simp [pick,lookup_eq_of_mem nd member]
  rw [chosen]
  refine ⟨rfl,?_⟩
  simpa [leafWords] using unpack_exact w p (sizes _ member)

def Exit (t : T) (w width : Nat) (wide : Bool) (qs : List Nat) (out : Reply Table) : Prop :=
  Collected t w width (positions qs) [] out ∧
  match out.1 with
  | .Err _ =>
    bytes out.2.proof = (bytes t.proof).take ((bytes t.proof).length % (8*w))
  | .Ok v =>
    v.val.length ≤ qs.length ∧
    ∃ rows, (pull w (positions qs)).run (bytes t.proof) = some (rows,bytes out.2.proof) ∧
      indices rows = positions qs ∧ (table v).map wire = rows.map (padRow wide w) ∧
      (table v).map imageOf = rows.map (image wide w) ∧
      (∀ a ∈ table v, a.2.length = width ∧ ∀ x ∈ a.2, x < 2^64) ∧
      ∀ q ∈ qs, ∃ words, (q,words) ∈ table v ∧
        ∀ leaf, (q,leaf) ∈ table v →
          leaf = leafWords w width (pick rows q) ∧
          encodeWords (leaf.drop (width-w)) = pick rows q

theorem images (t : T) (w width : Nat) (wide : Bool) (qs : List Nat) (out : Reply Table)
    (fit : w ≤ width) (pad : width = if wide then 64 else w)
    (h : Collected t w width (positions qs) [] out) :
    Exit t w width wide qs out := by
  refine ⟨h,?_⟩
  obtain ⟨_,_,remaining,result⟩ := h
  cases status : out.1 with
  | Err e =>
    rw [status] at result
    rw [remaining,truncated _ _ _ result.2.2]
  | Ok v =>
    rw [status] at result
    obtain ⟨_,rows,read,order,sizes,eq⟩ := result
    rw [List.nil_append] at eq
    obtain ⟨wireEq,hashEq,ranges⟩ := wire_exact _ _ _ rows v fit pad sizes eq
    refine ⟨?_,rows,read,order,wireEq,hashEq,ranges,responses _ _ rows v qs order sizes eq⟩
    have count := congrArg List.length eq
    have len := congrArg List.length order
    simp only [table,indices,List.length_map] at count len
    rw [count,len]
    exact position_count qs

/-- A call on the already selected keys of a supported phase. The sort
    and deduplication of the raw query vector are a caller obligation. -/
theorem supported (t : T) (bound : Bounded t) (src : Keys) (w width : Usize)
    (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) (v : FlatProtocol.Level)
    (member : v ∈ levels (shape k)) (qs : List Nat) (order : keys src.val = positions qs)
    (length : w.val = v.words)
    (pad : width.val = if !v.final && v.folds == 6 then 64 else v.words) :
    transcript.Transcript.merkle_leaves t src w width ⦃ out =>
      Exit t v.words width.val (!v.final && v.folds == 6) qs out ⦄ := by
  have cap := word_cap _ (ReaderLevel.signer_bounds k lo hi).2.2 v member
  have fit : v.words ≤ width.val := by rw [pad]; split <;> omega
  have scale : 8*w.val ≤ Usize.max := by
    have sufficient : 512 ≤ Usize.max := by scalar_tac
    omega
  apply spec_mono (leaves t src w width bound (length ▸ fit) scale)
  intro out h
  rw [length,order] at h
  exact images _ _ _ _ _ out fit pad h

end Compact.Portable.ReaderLeaves
