module
public import StandardMix
public import ReadLayout
public import MerkleNative

/-! The native root predicate compares all digest bytes in order. -/
@[expose] public section
namespace Compact.Portable.RootDecision
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce RustPilot
set_option maxHeartbeats 900000

def equalFrom (a b : hash.Digest) (i : Nat) : Prop :=
  ∀ j, i ≤ j → j < 32 → a.val[j]? = b.val[j]?

private theorem splitEqual (a b : hash.Digest) (i : Nat) (h : i < 32) :
    equalFrom a b i ↔ a.val[i]? = b.val[i]? ∧ equalFrom a b (i+1) := by
  constructor
  · intro z
    exact ⟨z _ (Nat.le_refl _) h, fun j hj => z j (by omega)⟩
  · rintro ⟨head,tail⟩ j hj hj'
    by_cases e : j = i
    · simpa [e] using head
    · exact tail j (by omega) hj'

theorem digest_loop (a b : hash.Digest) (i : Usize) (hi : i.val ≤ 32) :
    transcript.Transcript.merkle_digest_eq_loop a b i ⦃ out =>
      out.val = 32 ↔ equalFrom a b i.val ⦄ := by
  rw [transcript.Transcript.merkle_digest_eq_loop]
  by_cases more : i < 32#usize
  · simp only [more,ite_true]
    have h : i.val < 32 := more
    rw [Standard.index a i more,Standard.index b i more]
    simp only [bind_ok]
    rw [splitEqual _ _ _ h]
    have ai : i.val < a.val.length := by simpa using h
    have bi : i.val < b.val.length := by simpa using h
    simp only [List.getElem?_eq_getElem ai,List.getElem?_eq_getElem bi,Option.some.injEq]
    split
    next same =>
      step as ⟨next,hn⟩
      apply spec_mono (digest_loop a b next (by omega))
      intro out ho
      simp [same, ← hn, ho]
    next different =>
      rw [spec_ok]
      simp [different,Nat.ne_of_lt h]
  · simp only [more,ite_false,spec_ok]
    have hn : i.val = 32 := by
      have nm : ¬ i.val < 32 := more
      omega
    simp [hn,equalFrom]
    omega
termination_by 32 - i.val
decreasing_by
  scalar_tac

theorem digest_eq (a b : hash.Digest) :
    transcript.Transcript.merkle_digest_eq a b ⦃ out => out = true ↔ a.val = b.val ⦄ := by
  unfold transcript.Transcript.merkle_digest_eq
  apply spec_bind (digest_loop a b 0#usize (by decide))
  intro i h
  rw [spec_ok]
  simp only [decide_eq_true_eq]
  have h32 : i = 32#usize ↔ i.val = 32 := by scalar_tac
  rw [h32,h]
  constructor
  · intro eq
    apply List.ext_getElem?
    intro j
    by_cases hj : j < 32
    · exact eq j (Nat.zero_le _) hj
    · rw [List.getElem?_eq_none (by simpa using Nat.le_of_not_gt hj),
        List.getElem?_eq_none (by simpa using Nat.le_of_not_gt hj)]
  · intro eq
    simp [equalFrom,eq]


abbrev Nodes := Slice (U64 × hash.Digest)

def matchingFrom (nodes : Nodes) (root : hash.Digest) (i : Nat) : Prop :=
  ∀ j (valid : j < nodes.val.length), i ≤ j → nodes.val[j].2.val = root.val

theorem root_loop (nodes : Nodes) (root : hash.Digest) (i : Usize)
    (hi : i.val ≤ nodes.val.length) :
    transcript.Transcript.merkle_root_loop nodes root i ⦃ out =>
      out.val = nodes.val.length ↔ matchingFrom nodes root i.val ⦄ := by
  rw [transcript.Transcript.merkle_root_loop]
  by_cases more : i < nodes.len
  · simp only [more,ite_true]
    have h : i.val < nodes.val.length := by scalar_tac
    apply spec_bind (Slice.index_usize_spec nodes i h)
    rintro _ rfl
    apply spec_bind (digest_eq _ root)
    intro accepted eq
    cases accepted with
    | true =>
      simp only [ite_true] at *
      step as ⟨next,hn⟩
      apply spec_mono (root_loop nodes root next (by omega))
      intro out post
      rw [post]
      constructor
      · intro nextEq j valid le
        by_cases same : j = i.val
        · subst j
          exact eq.mp trivial
        · exact nextEq j valid (by omega)
      · intro all j valid le
        exact all j valid (by omega)
    | false =>
      simp only [Bool.false_eq_true, ite_false, spec_ok]
      constructor
      · intro stop
        omega
      · intro all
        have yes := all i.val h (Nat.le_refl _)
        have no := eq.mpr yes
        contradiction
  · simp only [more,ite_false,spec_ok]
    have h : i.val = nodes.val.length := by scalar_tac
    rw [h]
    simp only [true_iff]
    intro j valid l
    omega
termination_by nodes.val.length - i.val
decreasing_by scalar_tac

theorem compare (checked : Bool) (nodes : Nodes) (root : hash.Digest) :
    transcript.Transcript.merkle_root checked nodes root ⦃ out =>
      out = (if !checked || nodes.val.all (fun entry => entry.2.val == root.val)
        then .Ok () else .Err .MerkleRootMismatch) ⦄ := by
  cases checked with
  | false => simp [transcript.Transcript.merkle_root,spec_ok]
  | true =>
    simp only [transcript.Transcript.merkle_root,ite_true]
    apply spec_bind (root_loop nodes root 0#usize (Nat.zero_le _))
    intro i hi
    have exact : i = nodes.len ↔ nodes.val.all (fun entry => entry.2.val == root.val) = true := by
      have index : i = nodes.len ↔ i.val = nodes.val.length := by scalar_tac
      rw [index,hi,List.all_eq_true]
      constructor
      · intro h a mem
        obtain ⟨j,jh,eq⟩ := List.mem_iff_getElem.mp mem
        rw [← eq]
        exact beq_iff_eq.mpr (h j jh (Nat.zero_le _))
      · intro h j jh _
        exact beq_iff_eq.mp (h _ (List.getElem_mem _))
    by_cases eq : i = nodes.len
    · simp [require,eq,exact.mp eq,spec_ok]
    · simp [require,eq,mt exact.mpr eq,spec_ok]


theorem rootBytes_eq (a b : hash.Digest) :
    a.val = b.val ↔ rootBytes a = rootBytes b := by
  constructor
  · intro h
    exact congrArg rootBytes (Aeneas.Std.Array.ext a b h)
  · intro h
    exact congrArg (fun r : hash.Digest => r.val) (ReadStore.root_inj h)

theorem compare_bytes (checked : Bool) (nodes : Nodes) (root : hash.Digest) :
    transcript.Transcript.merkle_root checked nodes root ⦃ out =>
      out = (if !checked || (ReaderMerkle.nodes nodes.val).all
          (fun entry => entry.2 == rootBytes root)
        then .Ok () else .Err .MerkleRootMismatch) ⦄ := by
  have same (src : List ReaderMerkle.Entry) :
      src.all (fun entry => entry.2.val == root.val) =
        (ReaderMerkle.nodes src).all (fun entry => entry.2 == rootBytes root) := by
    simp only [ReaderMerkle.nodes,List.all_map,Function.comp_def]
    congr 1
    funext a
    apply Bool.eq_iff_iff.mpr
    simp only [beq_iff_eq]
    simp only [ReaderMerkle.node,bytes,Array.val_to_slice, rootBytes]
    simpa only [rootBytes] using rootBytes_eq a.2 root
  simpa only [same] using compare checked nodes root


/-- Once the traversal has a valid final frontier, the checked native
    decision is the same singleton test as the independent verifier. -/
theorem compare_frontier (checked : Bool) (nodes : Nodes) (root : hash.Digest)
    (frontier : MerkleFrontier.Frontier 0 (ReaderMerkle.nodes nodes.val)) :
    transcript.Transcript.merkle_root checked nodes root ⦃ out =>
      out = (if !checked || ReaderMerkle.nodes nodes.val == [(0,rootBytes root)]
        then .Ok () else .Err .MerkleRootMismatch) ⦄ := by
  have eq := MerkleFrontier.root_guard frontier (rootBytes root)
  simpa only [eq] using compare_bytes checked nodes root

end Compact.Portable.RootDecision
