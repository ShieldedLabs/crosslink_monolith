module

public import CompactFrame
public import Admission
public import RustCompact

/-!
Total correctness of the compact header, including integer conversions and
slice bounds. The input to these theorems is arbitrary machine byte slices.
-/

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatContract

set_option maxHeartbeats 1500000

theorem word (b : Slice U8) (i : Usize) (ok : i.val + 4 ≤ b.val.length) :
    RustRoster.u32_at b i ⦃ x => x.val = RosterSpec.read (bytes b) i.val 4 ⦄ := by
  unfold RustRoster.u32_at
  apply spec_bind (u16_at_spec _ _ (by omega))
  intro lo low
  have lb := u16_lt (bytes b) i.val
  step as ⟨j, hj⟩
  apply spec_bind (u16_at_spec _ _ (by omega))
  intro hi high
  have hb := u16_lt (bytes b) j.val
  step as ⟨a, ha⟩
  step as ⟨r, hr⟩
  rw [PilotBridge.read_four, Pilot.u32]
  simp only [hr, ha, high, low, hj]

theorem word_eq (b : Bytes) (i : Nat) (field : Octets 4) (ok : i + 4 ≤ b.length) :
    RosterSpec.read b i 4 = RosterSpec.le field.val ↔ (b.drop i).take 4 = field.val :=
  RosterSpec.le_injective (by
    rw [List.length_take, List.length_drop, field.property]
    omega)

def config (v f : Usize) (p : Slice U8) : Config := ⟨v.val, f.val, bytes p⟩

theorem dimensions (s p : Usize) :
    RustRoster.dimensions s p = ok (lengths s.val p.val) := by
  unfold RustRoster.dimensions lengths
  split
  · have hs : s.val = 238 := by scalar_tac
    split
    · have hp : p.val ≤ 1048576 := by scalar_tac
      simp [hs, hp]
    · have hp : ¬p.val ≤ 1048576 := by scalar_tac
      simp [hp]
  · have hs : s.val ≠ 238 := by scalar_tac
    simp [hs]

theorem supported (v f : Usize) (p : Slice U8) :
    RustRoster.supported v f p ⦃ b => b = configOK (config v f p) ⦄ := by
  unfold RustRoster.supported
  dsimp only
  split
  · have hv : v.val = 4 := by scalar_tac
    split
    · have hf : f.val = 1 := by scalar_tac
      split
      · have hp : p.val.length = 4 := by scalar_tac
        apply spec_bind (word _ _ (by scalar_tac))
        intro x hx
        have size : (bytes p).length = 4 := by simp [hp]
        have iff : x.val = 257 ↔ bytes p = [1,1,0,0] := by
          have eq := word_eq (bytes p) 0 ⟨[1,1,0,0], rfl⟩ (by omega)
          rw [hx]
          rw [List.drop_zero, List.take_of_length_le (le_of_eq size)] at eq
          exact eq
        rw [spec_ok]
        have key : x = 257#usize ↔ bytes p = [1,1,0,0] :=
          ⟨fun h => iff.mp (by rw [h]; rfl), fun h => UScalar.eq_of_val_eq (iff.mpr h)⟩
        simp [configOK, config, hv, hf, key]
      · have hp : p.val.length ≠ 4 := by scalar_tac
        have ne : bytes p ≠ [1,1,0,0] := fun h => hp (by simpa using congrArg List.length h)
        simp [spec_ok, configOK, config, ne]
    · have hf : f.val ≠ 1 := by scalar_tac
      simp [spec_ok, configOK, config, hf]
  · have hv : v.val ≠ 4 := by scalar_tac
    simp [spec_ok, configOK, config, hv]

/-- The Rust reader returns a subslice on precisely the canonical frames,
    with all trailing bytes accounted for by the four-byte size. -/
theorem payload (p : Slice U8) :
    RustRoster.payload p ⦃ d => d.map bytes = unframe (bytes p) ⦄ := by
  unfold RustRoster.payload
  dsimp only
  split
  · have small : ¬12 ≤ p.val.length := by scalar_tac
    simp [unframe, spec_ok, small]
  have big : 12 ≤ p.val.length := by scalar_tac
  have large : 12 ≤ (bytes p).length := by simpa using big
  apply spec_bind (word _ _ (by scalar_tac))
  intro w0 hw0
  have a : w0.val = 72369731 ↔ (bytes p).take 4 = [67,70,80,4] := by
    rw [hw0]
    exact word_eq (bytes p) 0 ⟨[67,70,80,4], rfl⟩ (by omega)
  split
  · have bad : w0.val ≠ 72369731 := by scalar_tac
    simp [spec_ok, unframe, ← a, bad]
  rename_i same0
  have good : w0.val = 72369731 := by simpa using same0
  apply spec_bind (word _ _ (by scalar_tac))
  intro w1 hw1
  have b : w1.val = 257 ↔ ((bytes p).drop 4).take 4 = [1,1,0,0] := by
    rw [hw1]
    exact word_eq (bytes p) 4 ⟨[1,1,0,0], rfl⟩ (by omega)
  split
  · have bad : w1.val ≠ 257 := by scalar_tac
    simp [spec_ok, unframe, ← b, bad]
  rename_i same1
  have other : w1.val = 257 := by simpa using same1
  apply spec_bind (word _ _ (by scalar_tac))
  intro w2 hw2
  have size : w2.val = RosterSpec.read (bytes p) 8 4 := hw2
  step as ⟨n, hn⟩
  split
  · have bad : w2.val ≠ p.val.length - 12 := by scalar_tac
    simp [spec_ok, unframe, ← size, bad]
  have eq : w2.val = p.val.length - 12 := by scalar_tac
  step as ⟨header, data, _, _, _, suffix⟩
  rw [unframe, ite_eq_left ⟨large, a.mp good, b.mp other, by rw [← size, bytes_length, eq]⟩]
  simp [bytes, suffix]

end Compact.Portable
