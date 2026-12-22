module

public import StandardBlock

/-! Exact domain bytes and ordered inputs for the two BLAKE3 calls
in the roster tree. No cryptographic hypothesis is used here. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 1600000
set_option maxRecDepth 4096

abbrev Children := Aeneas.Std.Array U8 64#usize

private def Joined (a b : Root) (out : Children) (stop : Nat) : Prop :=
  ∀ j, j < stop → ∀ hj : j < 32,
    (out.val[j]'(by simp; omega)) = a.val[j]'(by simpa) ∧
    (out.val[32+j]'(by simp; omega)) = b.val[j]'(by simpa)

private theorem join_loop (a b : Root) (out : Children) (i : Usize)
    (done : Joined a b out i.val) :
    RustRoster.join_loop a b out i ⦃ z => z.val = a.val ++ b.val ⦄ := by
  rw [RustRoster.join_loop]
  split
  · have hi : i.val < 32 := by scalar_tac
    simp (disch := simpa using hi) only [index, bind_ok]
    apply spec_bind (Array.update_spec _ _ _ (by scalar_tac))
    rintro _ rfl
    step as ⟨k,hk⟩
    apply spec_bind (Array.update_spec _ _ _ (by scalar_tac))
    rintro _ rfl
    step as ⟨next,hn⟩
    apply join_loop a b _ next
    intro j lt bound
    simp only [Array.set_val_eq, List.getElem_set, hk]
    by_cases e : i.val = j
    · subst j
      split_ifs <;> first | exact ⟨rfl,rfl⟩ | omega
    · have old := done j (by omega) bound
      split_ifs <;> first | exact old | omega
  · have large : 32 ≤ i.val := by scalar_tac
    rw [spec_ok]
    apply List.ext_getElem (by simp)
    intro j h _
    have bound : j < 64 := by simpa using h
    by_cases lt : j < 32
    · rw [List.getElem_append_left (by simpa)]
      exact (done j (by omega) lt).1
    · rw [List.getElem_append_right (by simp; omega)]
      have eq := (done (j-32) (by omega) (by omega)).2
      simpa only [Array.property, show (32#usize).val = 32 by rfl, show 32+(j-32) = j by omega] using eq
termination_by 32 - i.val
decreasing_by scalar_decr_tac

theorem join (a b : Root) :
    RustRoster.join a b ⦃ z => bytes z.to_slice = rootBytes a ++ rootBytes b ⦄ := by
  unfold RustRoster.join
  apply spec_mono (join_loop a b _ 0#usize (by intro j h; exact False.elim (Nat.not_lt_zero j h)))
  intro z eq
  simp [bytes, rootBytes, eq]

abbrev standard := RustRoster.Standard.Insts.Rust_rosterRosterHash

theorem hash_laws : Tree.HashLaws standard where
  leaf row x source := by
    have size : row.val.length = 56 := by
      rw [← bytes_length, source]
      exact (memberWire x).property
    unfold standard RustRoster.Standard.Insts.Rust_rosterRosterHash
    simp only [RustRoster.Standard.Insts.Rust_rosterRosterHash.leaf, lift, bind_ok]
    split
    · scalar_tac
    apply spec_mono (derive _ _ (by simp) (by omega))
    intro z eq
    rw [eq, source, Member.leaf]
    apply congrArg (fun d => ApplicationHash.derive d x.leafInput)
    simp [bytes, leafDomain]
    decide +kernel
  node a b x y l r := by
    unfold standard RustRoster.Standard.Insts.Rust_rosterRosterHash
    simp only [RustRoster.Standard.Insts.Rust_rosterRosterHash.node, lift, bind_ok]
    apply spec_bind (join a b)
    intro both hb
    apply spec_mono (derive _ _ (by simp) (by simp))
    intro z eq
    rw [eq, hb, l, r, branch]
    apply congrArg (fun d => ApplicationHash.derive d (x.val ++ y.val))
    simp [bytes, branchDomain]
    decide +kernel

theorem digest (i : Input) :
    RustRoster.standard_root i.rows ⦃ z => rootBytes z = (rosterDigest i.r).val ⦄ :=
  Tree.digest standard hash_laws i

end Compact.Portable.Standard
