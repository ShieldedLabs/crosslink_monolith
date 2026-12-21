module

public import CompactPortable

/-! The extracted reader compares all 32 commitment bytes at offset 206. -/

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec

abbrev Root := Aeneas.Std.Array U8 32#usize

def rootBytes (root : Root) : Bytes := root.val.map (fun b => UInt8.ofBitVec b.bv)

def asRoot (d : Digest) : Root :=
  .from (d.val.map (fun x => (⟨x.toBitVec⟩ : U8))) (by simp [d.property])

@[simp] theorem root_bytes (d : Digest) : rootBytes (asRoot d) = d.val := by
  simp [asRoot, rootBytes, Function.comp_def]

@[simp] theorem root_size (r : Root) : (rootBytes r).length = 32 := by
  simp [rootBytes]

set_option maxHeartbeats 1000000

private theorem matches_loop (s : Slice U8) (r : Root) (i : Usize) (n : s.val.length = 238) :
    RustRoster.matches_root_loop s r i ⦃ b => (b = true ↔
      ∀ k, i.val ≤ k → k < 32 →
      Pilot.byte (bytes s) (206+k) = Pilot.byte (rootBytes r) k) ⦄ := by
  unfold RustRoster.matches_root_loop
  split
  · have cur : i.val < 32 := by scalar_tac
    step as ⟨k, hk⟩
    step as ⟨x, hx⟩
    step as ⟨y, hy⟩
    have eq : x = y ↔
        Pilot.byte (bytes s) (206+i.val) = Pilot.byte (rootBytes r) i.val := by
      rw [byte_eq _ _ (by omega)]
      have atRoot : Pilot.byte (rootBytes r) i.val = y.val := by
        have size : i.val < r.val.length := by simpa using cur
        simp [Pilot.byte, rootBytes, List.getElem?_eq_getElem size, hy]
      rw [atRoot]
      constructor
      · intro h
        exact (by simpa [hx, hk] using congrArg UScalar.val h)
      · intro h
        apply UScalar.eq_of_val_eq
        simpa [hx, hk] using h
    split
    · rename_i ne
      simp only [spec_ok, Bool.false_eq_true, false_iff]
      exact fun h => (bne_iff_ne.mp ne) (eq.mpr (h i.val le_rfl cur))
    · rename_i same
      have e := eq.mp (UScalar.eq_of_val_eq (by simpa using same))
      step as ⟨next, hnext⟩
      apply spec_mono (matches_loop s r next n)
      intro ok ih
      rw [ih]
      constructor
      · intro h j low high
        by_cases hj : j = i.val
        · exact hj.symm ▸ e
        · exact h j (by omega) high
      · exact fun h j low => h j (by omega)
  · have done : 32 ≤ i.val := by scalar_tac
    simp only [spec_ok, true_iff]
    intro k lo hi
    omega
termination_by 32 - i.val
decreasing_by scalar_decr_tac

private theorem byteNat (x : Bytes) (i : Nat) (h : i < x.length) :
    Pilot.byte x i = x[i].toNat := by
  simp [Pilot.byte, List.getElem?_eq_getElem h]

theorem compare_root (s : Slice U8) (r : Root) (n : s.val.length = 238) :
    RustRoster.matches_root s r ⦃ b => (b = true ↔ (bytes s).drop 206 = rootBytes r) ⦄ := by
  apply spec_mono (matches_loop s r 0#usize n)
  intro b hb
  rw [hb]
  have size : ((bytes s).drop 206).length = 32 := by simp [n]
  constructor
  · intro eq
    apply List.ext_getElem (size.trans (root_size r).symm)
    intro i lt rt
    apply UInt8.toNat_inj.mp
    rw [List.getElem_drop]
    exact (byteNat _ _ (by simp [n]; omega : 206+i < (bytes s).length)).symm.trans
      ((eq i (Nat.zero_le _) (by omega)).trans (byteNat _ _ rt))
  · intro eq i _ high
    have hit := congrArg (fun a : Bytes => Pilot.byte a i) eq
    simpa only [Pilot.byte, List.getElem?_drop] using hit

end Compact.Portable
