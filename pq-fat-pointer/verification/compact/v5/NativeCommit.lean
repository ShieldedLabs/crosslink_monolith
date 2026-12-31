module
public import NativeCollection

/-! On an accepted root, every original occurrence retrieves its own
    answer while exactly one ordered vector of full paths is appended. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustNonce RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 1250000
set_option maxRecDepth 2048

theorem commit (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (t u z : T)
    (root : Root) (queries : Slice U64) (qs : List Nat)
    (source : ReaderLeaves.keys queries.val = qs)
    (count : qs.length = v.count) (inside : ∀ i ∈ qs, i < 2^v.depth)
    (leaves : ReaderLeaves.Table) (rows : List Node) (levels : ReaderMerkle.Levels)
    (top : List Node)
    (read : ReaderLeaves.Collected t v.words (ReadStore.width v) (positions qs) [] (.Ok leaves,u))
    (fetched : (ReaderLeaves.pull v.words (positions qs)).run (bytes t.proof) =
      some (rows,bytes u.proof))
    (walk : History parentHash v.depth (leafImages v rows) top (ReaderMerkle.images levels))
    (room : t.read.openings.val.length < Usize.max)
    (same : ReaderMerkle.Kept t z) (accept : Matches t root top)
    (seen : (observe v qs).run (bytes t.proof) =
      some ((rows,top,ReaderMerkle.images levels),bytes z.proof)) :
    (do let (rs,after) ← transcript.Transcript.merkle_paths z queries leaves.deref levels.deref
        ok ((.Ok rs,after) : Reply ReaderPaths.Rows)) ⦃ out => Exit t root v qs out ⦄ := by
  obtain ⟨stored,sizes⟩ := ReaderPaths.collected read fetched
  have history : History parentHash v.depth (rows.map (leafHash v.words (ReadStore.width v)))
      top (ReaderPaths.saved levels.deref) := by
    rw [leafHashes (v.folds == 6) _ _ _ (width_eq _ v member) (width_fit k lo hi v member) sizes]
    simpa only [ReaderPaths.saved,ReaderMerkle.images,alloc.vec.Vec.deref,
      Slice.from_val,leafImages] using walk
  have vacant : z.read.openings.val.length < Usize.max := by rw [same.log]; exact room
  apply spec_bind (ReaderPaths.supported t u z queries leaves levels.deref k lo hi v member
    (ReadStore.width v) qs rows top source count inside read fetched history vacant)
  rintro ⟨rs,after⟩ ⟨write,payload⟩
  rw [uncurry_apply_pair,spec_ok]
  refine ⟨rows,top,ReaderMerkle.images levels,?_,accept,stored.1,sizes,payload,z,same,?_⟩
  · have remaining : after.proof = z.proof := write.unread
    rw [remaining]
    exact seen
  · simpa only [ReaderPaths.saved,ReaderMerkle.images,alloc.vec.Vec.deref,
      Slice.from_val] using write

theorem decision (t z : T) (root : Root) (top : ReaderMerkle.Table)
    (d : Nat) (xs : List Node) (levels : List (List Node))
    (same : ReaderMerkle.Kept t z)
    (start : Frontier d xs)
    (walk : History parentHash d xs (ReaderMerkle.nodes top.val) levels) :
    transcript.Transcript.merkle_root z.checked top.deref root ⦃ out =>
      (out = .Ok () ∧ Matches t root (ReaderMerkle.nodes top.val)) ∨
      (out = .Err .MerkleRootMismatch ∧ ¬Matches t root (ReaderMerkle.nodes top.val)) ⦄ := by
  have eq : top.deref.val = top.val := by rw [alloc.vec.Vec.deref,Slice.from_val]
  have last := RootDecision.after_history z.checked top.deref root d xs levels start
    (by rw [eq]; exact walk)
  rw [eq,same.mode] at last
  rw [same.mode]
  apply spec_mono last
  intro out h
  split at h
  next yes => exact .inl ⟨h,by simpa [Matches] using yes⟩
  next no => exact .inr ⟨h,by simpa [Matches] using no⟩

end Compact.Portable.ReaderOpening
