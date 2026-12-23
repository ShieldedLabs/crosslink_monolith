module
public import NativeCommit
public import NativeWidth

/-! Exact projected Transcript::merkle, from unsorted queries to the
    first failing read, failed root guard or fully recorded opening.
    Unchecked recording has its own explicit root bypass. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustNonce RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 2400000
set_option maxRecDepth 2500

private theorem propagate (e : TranscriptVerifierError) :
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
      ReaderPaths.Rows (core.convert.FromSame TranscriptVerifierError) (.Err e) =
    ok (.Err e) := by
  change Aeneas.Std.bind (ok e)
    (fun z => ok (.Err z : core.result.Result ReaderPaths.Rows TranscriptVerifierError)) = _
  rw [bind_ok]

theorem native (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (t : T) (bounded : Bounded t)
    (room : t.read.openings.val.length < Usize.max) (root : Root) (d w p : Usize)
    (hd : d.val = v.depth) (length : w.val = v.words) (pad : p.val = ReadStore.width v)
    (queries : Slice U64) (qs : List Nat) (source : ReaderLeaves.keys queries.val = qs)
    (count : qs.length = v.count) (inside : ∀ i ∈ qs, i < 2^v.depth) :
    transcript.Transcript.merkle t root d queries w p ⦃ out => Exit t root v qs out ⦄ := by
  obtain ⟨_,_,positive,cap⟩ := PositionRoute.level_bounds _
    (ReaderLevel.signer_bounds k lo hi).1.2 v member
  have nonempty : qs ≠ [] := by intro eq; simp [eq] at count; omega
  obtain ⟨keys,sorted,_⟩ := found (ReaderOrder.native_sort queries)
  have first := collect k lo hi v member t bounded queries w p length pad
  rw [sorted,bind_ok,source] at first
  rw [transcript.Transcript.merkle,sorted,bind_ok]
  apply spec_bind first
  rintro ⟨status,u⟩ read
  cases status with
  | Err e =>
    obtain ⟨⟨same,_,_,err,short,_⟩,_⟩ := read
    simp only [uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,bind_ok,
      propagate,spec_ok]
    exact ⟨same,.inl ⟨err,by rw [observe_run,short]; rfl⟩⟩
  | Ok leaves =>
    have geometry : ∀ entry ∈ leaves.deref.val, ReaderLeaves.Sized (ReadStore.width v) entry :=
      fun entry h => ⟨(leaf_cap k lo hi v member read entry h).1,width_cap k lo hi v member⟩
    obtain ⟨fetch,small,rows,fetched,keysEq,_,imageEq,_⟩ := read
    have stable := fetch.1
    simp only [uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,bind_ok]
    apply spec_bind (ReaderLeaves.nodes leaves (ReadStore.width v) geometry)
    rintro initial ⟨hash,size⟩
    have exactImage : ReaderMerkle.nodes initial.val = leafImages v rows := hash.trans imageEq
    have enough : 2 * initial.val.length ≤ Usize.max := by
      have minSize : 452 ≤ Usize.max := by scalar_tac
      omega
    have frontier : Frontier v.depth (leafImages v rows) := by
      apply selected _ nonempty inside
      simpa [leafImages,indices,image,Function.comp_def] using keysEq
    apply spec_bind (ReaderMerkle.native_climb u stable.limit initial enough d)
    rintro ⟨status,z⟩ ⟨kept,outcome⟩
    have same : ReaderMerkle.Kept t z := stable.trans kept
    cases status with
    | Err e =>
      obtain ⟨err,short⟩ := outcome
      simp only [uncurry_apply_pair,bind_ok,
        propagate,spec_ok]
      refine ⟨same,.inl ⟨err,?_⟩⟩
      unfold ReaderMerkle.traversed at short
      rw [hd,exactImage] at short
      simp [observe_run,fetched,short]
    | Ok pair =>
      obtain ⟨top,levels⟩ := pair
      obtain ⟨visited,history⟩ := outcome
      unfold ReaderMerkle.traversed at visited
      rw [hd,exactImage] at visited history
      have seen : (observe v qs).run (bytes t.proof) =
          some ((rows,ReaderMerkle.nodes top.val,ReaderMerkle.images levels),bytes z.proof) := by
        simp [observe_run,fetched,visited]
      simp only [uncurry_apply_pair,bind_ok]
      apply spec_bind (decision t z root top _ _ _ same frontier history)
      rintro r (⟨rfl,good⟩|⟨rfl,bad⟩)
      · simp only [bind_ok]
        exact commit k lo hi v member t u z root queries qs source count inside leaves
          rows levels _ fetch fetched history room same good seen
      · simp only [bind_ok,propagate,spec_ok]
        exact ⟨same,.inr ⟨rfl,rows,_,_,seen,bad⟩⟩

end Compact.Portable.ReaderOpening
