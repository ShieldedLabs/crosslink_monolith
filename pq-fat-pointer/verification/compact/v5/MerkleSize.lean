module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
import all TapeBufferReader
public import MerkleStored

/-! Sizes of transient and saved frontiers, including every externally
    read sibling and every digest carried from a lower level. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec PhysicalTape

set_option maxHeartbeats 1400000

def Digests (xs : List Node) : Prop := ∀ x ∈ xs, x.2.length = 32
def Complete (r : Request) : Prop := r.value.length = 32 ∧ ∀ b ∈ r.peer, b.length = 32

theorem scan_size (xs : List Node) (full : Digests xs) :
    (scan xs).length ≤ xs.length ∧ ∀ r ∈ scan xs, Complete r := by
  match xs with
  | [] => simp [scan]
  | [(i,x)] =>
    have len : x.length = 32 := full _ (by exact List.mem_cons_self ..)
    simp [scan,Complete,len]
  | (i,x) :: (j,y) :: rest =>
    simp only [Digests,List.forall_mem_cons] at full
    obtain ⟨a,b,more⟩ := full
    rw [scan]
    split
    · obtain ⟨le,h⟩ := scan_size rest more
      simp only [List.length_cons,List.forall_mem_cons]
      exact ⟨by omega,⟨a,by simpa using b⟩,h⟩
    · have tail : Digests ((j,y) :: rest) := List.forall_mem_cons.mpr ⟨b,more⟩
      obtain ⟨le,h⟩ := scan_size _ tail
      rw [List.length_cons,List.length_cons,List.forall_mem_cons]
      exact ⟨Nat.succ_le_succ le,⟨a,by simp⟩,h⟩
termination_by xs.length
decreasing_by all_goals simp

theorem sibling_size {A : Type} (f g : Bytes → Program A)
    (same : ∀ x, x.length = 32 → f x = g x) :
    (PhysicalChecks.back PhysicalChecks.sibling >>= f) =
      (PhysicalChecks.back PhysicalChecks.sibling >>= g) := by
  funext t
  change execute (_ >>= f) t = execute (_ >>= g) t
  obtain ⟨raw,h,_⟩ := TapeBufferReader.found (TapeDigest.sibling t.back)
  rw [PhysicalTape.bind_run,PhysicalTape.bind_run,PhysicalChecks.back,exec_primitive,
    PhysicalChecks.sibling,h,Aeneas.Std.bind_ok,Aeneas.Std.bind_ok]
  rcases raw with _ | ⟨v,rem⟩
  · simp only [Option.map_none,Aeneas.Std.bind_ok]
  have len : (RustPilot.bytes v.to_slice).length = 32 := by simp
  simp only [Option.map_some,Aeneas.Std.bind_ok,same _ len]

private theorem oriented (i : Nat) (x y : Bytes) (a : x.length = 32) (b : y.length = 32) :
    Digests (entries (orderPair i x y)) := by
  rw [entries_order]
  split <;> simp [Digests,a,b]

private theorem paired_sizes {A : Type} (rs : List Request) (full : ∀ r ∈ rs, Complete r)
    (f g : List Branch → Program A)
    (same : ∀ ps, List.Forall₂ Fills rs ps → Digests (ps.flatMap entries) → f ps = g ps) :
    (rs.mapM (fill (PhysicalChecks.back PhysicalChecks.sibling)) >>= f) =
      (rs.mapM (fill (PhysicalChecks.back PhysicalChecks.sibling)) >>= g) := by
  induction rs generalizing f g with
  | nil => simpa using same [] .nil (by simp [Digests])
  | cons r rs ih =>
    obtain ⟨⟨v,peer⟩,more⟩ := List.forall_mem_cons.mp full
    rw [List.mapM_cons]
    cases h : r.peer with
    | none =>
      simp only [fill,h,bind_assoc,pure_bind]
      apply sibling_size
      intro b len
      apply ih more
      intro ps paired sizes
      apply same _ (.cons ⟨b,Or.inl h,rfl⟩ paired)
      rw [List.flatMap_cons]
      exact List.forall_mem_append.mpr ⟨oriented _ _ _ v len,sizes⟩
    | some b =>
      simp only [fill,h,bind_assoc,pure_bind]
      apply ih more
      intro ps paired sizes
      apply same _ (.cons ⟨b,Or.inr h,rfl⟩ paired)
      rw [List.flatMap_cons]
      exact List.forall_mem_append.mpr ⟨oriented _ _ _ v (peer b (by simp [h])),sizes⟩

private theorem expanded (ps : List Branch) :
    (ps.flatMap entries).length = 2 * ps.length := by
  induction ps with
  | nil => rfl
  | cons p ps ih =>
    rw [List.flatMap_cons,List.length_append,ih,List.length_cons]
    simp [entries]
    omega

structure SizedTrace (cap : Nat) (tr : Trace) : Prop where
  final_size : tr.1.length ≤ cap
  final_digests : Digests tr.1
  levels : ∀ tbl ∈ tr.2, tbl.length ≤ 2*cap ∧ Digests tbl

/-- Each pair gives just one parent. Each level saves both digests,
    so its expanded table needs at most twice the initial capacity. -/
theorem visit_sizes {A : Type} (d cap : Nat) (xs : List Node) (full : Digests xs)
    (small : xs.length ≤ cap) (f g : Trace → Program A)
    (same : ∀ tr, History parentHash d xs tr.1 tr.2 → SizedTrace cap tr → f tr = g tr) :
    (traverse d xs >>= f) = (traverse d xs >>= g) := by
  induction d generalizing xs f g with
  | zero =>
    simpa [traverse,visit] using same (xs,[]) (.root xs) ⟨small,full,by simp⟩
  | succ d ih =>
    unfold traverse at *
    rw [visit]
    simp only [bind_assoc,pure_bind]
    obtain ⟨count,complete⟩ := scan_size xs full
    apply paired_sizes _ complete
    intro pairs ok size
    have bounded : pairs.length ≤ cap := ok.length_eq ▸ count.trans small
    have valid : Digests (pairs.map (compress parentHash)) := by
      simp [Digests,compress,parentHash,FlatProtocol.Hash.hash,Blake3Chunk.write]
    apply ih _ valid (by simpa using bounded)
    rintro ⟨top,levels⟩ h sizes
    apply same _ (.step ok h)
    refine ⟨sizes.final_size,sizes.final_digests,?_⟩
    exact List.forall_mem_cons.mpr ⟨⟨by rw [expanded]; omega,size⟩,sizes.levels⟩

end Compact.Portable.MerkleFrontier
