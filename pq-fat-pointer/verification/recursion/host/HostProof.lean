module

public import Geometry
public import RecLayout

/-!
# Connecting the Aeneas projection to the circuit geometry

The flag function is translated whole. All other results refer to the
expressions selected in project.py. The enclosing loops, memory and
assignment of their inputs are outside the arithmetic projection.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP

namespace RecursiveV3.Host
set_option maxHeartbeats 1000000

theorem flags (first last : Bool) :
    Geometry.flags first last ⦃ t => t.val = Layout.flags first last ⦄ := by
  cases first <;> cases last <;> unfold Geometry.flags Geometry.START Geometry.END Geometry.KEYED
    Geometry.ROOT <;> simp only [Bool.false_eq_true, ↓reduceIte, lift, bind_ok, spec_ok] <;> rfl

theorem build (width used : Usize)
    (w : width.val = 48 ∨ width.val = 64) (lo : 0 < used.val) (hi : used.val ≤ width.val) :
    Geometry.build width used ⦃ a =>
      a.1.val = Layout.skip width.val used.val ∧
      a.2.val = Layout.blocks width.val used.val ⦄ := by
  obtain ⟨_, _, cap, _⟩ := Layout.shape w lo hi
  unfold Layout.blocks Layout.skip at cap
  unfold Geometry.build
  step as ⟨pad, hp⟩
  step as ⟨sk, hs⟩
  step as ⟨n, hn⟩
  step as ⟨k, hk⟩
  simp [Layout.blocks, Layout.skip, hk, hn, hs, hp]

theorem shape (width used skip : Usize)
    (w : width.val = 48 ∨ width.val = 64) (lo : 0 < used.val) (hi : used.val ≤ width.val)
    (h : skip.val = Layout.skip width.val used.val) :
    Geometry.shape width used skip ⦃ a =>
      a.1.val = Layout.blocks width.val used.val ∧
      a.2.val = Layout.leading width.val used.val ⦄ := by
  obtain ⟨_, _, cap, _⟩ := Layout.shape w lo hi
  unfold Layout.blocks Layout.skip at cap
  unfold Layout.skip at h
  unfold Geometry.shape
  step as ⟨n, hn⟩
  step as ⟨k, hk⟩
  step as ⟨pad, hp⟩
  step as ⟨m, hm⟩
  simp [Layout.blocks, Layout.skip, Layout.leading, hk, hn, hm, hp, h]

theorem sibling (side j : Usize) (s : side.val < 2) (word : j.val < 4) :
    Geometry.sibling side j ⦃ k =>
      k.val = Layout.sibling side.val j.val ∧ 4 ≤ k.val ∧ k.val < 12 ⦄ := by
  unfold Geometry.sibling
  step as ⟨a, ha⟩
  step as ⟨b, hb⟩
  step as ⟨k, hk⟩
  simp only [Layout.sibling]
  scalar_tac

theorem projection (first j : Usize) (offset : first.val < 2^18) (word : j.val < 64) :
    Geometry.projection first j ⦃ a =>
      (a.1.val, a.2.val) = Layout.cell first.val j.val ⦄ := by
  unfold Geometry.projection
  step as ⟨n, hn⟩
  step as ⟨i, hi⟩
  step as ⟨r, hr⟩
  step as ⟨k, hk⟩
  simp [Layout.cell, hk, hr, hi, hn]

private theorem same (x y : Usize) : decide (x = y) = (x.val == y.val) := by
  apply Bool.eq_iff_iff.mpr
  simp only [decide_eq_true_eq, beq_iff_eq]
  exact ⟨fun e => e ▸ rfl, UScalar.val_eq_imp x y⟩

theorem witness (width j : Usize) (block : j.val < width.val/8) :
    Geometry.witness width j ⦃ t => t.val = Layout.leafTag width.val j.val ⦄ := by
  unfold Geometry.witness
  step as ⟨k, hk⟩
  step as ⟨n, hn⟩
  apply spec_mono (flags _ _)
  intro t ht
  simp [ht, Layout.leafTag, same, hn, hk]

theorem control (i leaves blocks skip : Usize)
    (lo : 0 < blocks.val) (hi : blocks.val ≤ 8) :
    Geometry.control i leaves blocks skip ⦃ a =>
      (a.1, a.2.1, a.2.2.val) = Layout.control i.val leaves.val blocks.val skip.val ⦄ := by
  unfold Geometry.control
  step as ⟨j, hj⟩
  have hj' : j.val < blocks.val := by rw [hj]; exact Nat.mod_lt _ lo
  by_cases h : i < leaves
  · have hv : i.val < leaves.val := by scalar_tac
    simp only [ite_eq_left h, bind_ok, Layout.control, ite_eq_left hv]
    step as ⟨k, hk⟩
    by_cases zero : j = 0#usize
    · simp only [zero, decide_true, ↓reduceIte, bind_ok]
      apply spec_bind (flags _ _)
      intro t ht
      simp [ht, hk, ← hj, zero, same]
    · simp only [decide_eq_true_eq, ite_eq_right zero, bind_ok]
      apply spec_bind (flags _ _)
      intro t ht
      have pos : 0 < j.val := by scalar_tac
      have nonzero : (j.val + skip.val == 0) = false :=
        beq_eq_false_iff_ne.mpr (by omega)
      simp [ht, hk, ← hj, same, zero, Nat.ne_of_gt pos, nonzero]
  · have hv : ¬ i.val < leaves.val := by scalar_tac
    simp only [ite_eq_right h, bind_ok, Layout.control, ite_eq_right hv]
    apply spec_bind (flags _ _)
    intro t ht
    simp [ht]

/-- The actual flags computed by both selected sites agree at the same
physical call. The witness uses the unskipped logical block number. -/
theorem same_tag (width used skip blocks i leaves j : Usize)
    (w : width.val = 48 ∨ width.val = 64) (lo : 0 < used.val) (hi : used.val ≤ width.val)
    (sk : skip.val = Layout.skip width.val used.val)
    (stride : blocks.val = Layout.blocks width.val used.val) (leaf : i.val < leaves.val)
    (logical : j.val = i.val % blocks.val + skip.val) :
    (do
      let t ← Geometry.control i leaves blocks skip
      let u ← Geometry.witness width j
      ok (t.2.2, u)) ⦃ p => p.1 = p.2 ⦄ := by
  obtain ⟨pos, bound, extent, _⟩ := Layout.shape w lo hi
  have p : 0 < blocks.val := by omega
  have live := Nat.mod_lt i.val p
  have fits : j.val < width.val/8 := by omega
  apply spec_bind (control _ _ _ _ p (by omega))
  intro t ht
  apply spec_bind (witness _ _ fits)
  intro u hu
  apply (spec_ok _).mpr
  apply UScalar.val_eq_imp
  have matchTags := congrArg (fun x : Bool × Bool × Nat => x.2.2) ht
  change t.2.2.val = _ at matchTags
  rw [sk, stride] at matchTags logical
  change t.2.2.val = u.val
  exact matchTags.trans ((Layout.control_leaf leaf w lo hi).trans
    ((congrArg (Layout.leafTag width.val) logical.symm).trans hu.symm))

end RecursiveV3.Host
