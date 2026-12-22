module
public import RootDecision
public import MerkleHistory

/-! Exact root decisions after traversal, including the unchecked reader. -/
@[expose] public section
namespace Compact.Portable.RootDecision
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce
open FlatSpec MerkleFrontier

theorem after_history (checked : Bool) (nodes : Nodes) (root : hash.Digest)
    (depth : Nat) (leaves : List Node) (levels : List (List Node))
    (start : Frontier depth leaves)
    (walk : History parentHash depth leaves (ReaderMerkle.nodes nodes.val) levels) :
    transcript.Transcript.merkle_root checked nodes root ⦃ out =>
      out = (if !checked || ReaderMerkle.nodes nodes.val == [(0,rootBytes root)]
        then .Ok () else .Err .MerkleRootMismatch) ⦄ :=
  compare_frontier checked nodes root (history_top walk start)

theorem checked_history (nodes : Nodes) (root : hash.Digest)
    (depth : Nat) (leaves : List Node) (levels : List (List Node))
    (start : Frontier depth leaves)
    (walk : History parentHash depth leaves (ReaderMerkle.nodes nodes.val) levels) :
    transcript.Transcript.merkle_root true nodes root ⦃ out =>
      (out = .Ok () ↔ ReaderMerkle.nodes nodes.val = [(0,rootBytes root)]) ∧
      (out = .Err .MerkleRootMismatch ↔ ReaderMerkle.nodes nodes.val ≠ [(0,rootBytes root)]) ⦄ := by
  apply spec_mono (after_history true nodes root depth leaves levels start walk)
  intro out h
  simp only [Bool.not_true, Bool.false_or, beq_iff_eq] at h
  by_cases same : ReaderMerkle.nodes nodes.val = [(0,rootBytes root)]
  · simp [h,same]
  · simp [h,same]

end Compact.Portable.RootDecision
