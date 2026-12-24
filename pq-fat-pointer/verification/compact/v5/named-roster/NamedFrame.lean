module
public import Pilot

@[expose] public section
namespace NamedRoster.Frame
abbrev Bytes := List UInt8

def marker : Bytes := [67, 70, 80, 5, 1, 1, 0, 0]

def parameters : Bytes := [1, 1, 0, 0]

def lengths (statement packet : Nat) : Bool :=
  decide (statement = 238 ∧ packet ≤ 1048576 ∧ 12 ≤ packet)

def supported (version profile : Nat) (params : Bytes) : Bool :=
  decide (version = 5 ∧ profile = 1 ∧ params.length = 4 ∧
    Pilot.u32 params 0 = Pilot.u32 parameters 0)

def unframe (packet : Bytes) : Option Bytes :=
  if 12 ≤ packet.length ∧ Pilot.u32 packet 0 = Pilot.u32 marker 0 ∧
      Pilot.u32 packet 4 = Pilot.u32 marker 4 ∧ Pilot.u32 packet 8 = packet.length - 12 then
    some (packet.drop 12)
  else none

open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot

theorem dimensions (s p : Usize) :
    RustRoster.dimensions s p = ok (lengths s.val p.val) := by
  unfold RustRoster.dimensions lengths
  split
  · have hs : s.val = 238 := by scalar_tac
    split
    · have hp : p.val ≤ 1048576 := by scalar_tac
      simp [hs, hp]
    · have hp : ¬ p.val ≤ 1048576 := by scalar_tac
      simp [hp]
  · have hs : s.val ≠ 238 := by scalar_tac
    simp [hs]

theorem supported_checked (v f : Usize) (p : Slice U8) :
    RustRoster.supported v f p ⦃ out => out = supported v.val f.val (bytes p) ⦄ := by
  unfold RustRoster.supported supported
  dsimp only
  split
  · have version : v.val = 5 := by scalar_tac
    split
    · have profile : f.val = 1 := by scalar_tac
      split
      · have size : p.val.length = 4 := by scalar_tac
        apply spec_bind (u32_at_spec p 0#usize (by scalar_tac))
        intro word eq
        have decoded : word.val = Pilot.u32 (bytes p) 0 := eq
        have word_eq : word = 257#usize ↔ Pilot.u32 (bytes p) 0 = 257 :=
          ⟨fun h => by rw [← decoded, h]; rfl, fun h => UScalar.eq_of_val_eq (decoded.trans h)⟩
        simp [spec_ok, version, profile, size, word_eq, show Pilot.u32 parameters 0 = 257 by decide]
      · have size : p.val.length ≠ 4 := by scalar_tac
        simp [spec_ok, size]
    · have profile : f.val ≠ 1 := by scalar_tac
      simp [spec_ok, profile]
  · have version : v.val ≠ 5 := by scalar_tac
    simp [spec_ok, version]

theorem unframe_checked (p : Slice U8) :
    RustRoster.payload p ⦃ out => out.map bytes = unframe (bytes p) ⦄ := by
  have first : Pilot.u32 marker 0 = 89146947 := by decide
  have second : Pilot.u32 marker 4 = 257 := by decide
  unfold RustRoster.payload
  dsimp only
  split
  · have tooShort : ¬ 12 ≤ p.val.length := by scalar_tac
    simp [spec_ok, unframe, tooShort]
  have fits : 12 ≤ p.val.length := by scalar_tac
  apply spec_bind (u32_at_spec p 0#usize (by scalar_tac))
  intro wordTag tag
  split
  · have no : Pilot.u32 (bytes p) 0 ≠ 89146947 := by scalar_tac
    simp [spec_ok, unframe, first, no]
  have yes : Pilot.u32 (bytes p) 0 = 89146947 := by scalar_tac
  apply spec_bind (u32_at_spec p 4#usize (by scalar_tac))
  intro wordProfile profile
  split
  · have no : Pilot.u32 (bytes p) 4 ≠ 257 := by scalar_tac
    simp [spec_ok, unframe, second, no]
  have yesProfile : Pilot.u32 (bytes p) 4 = 257 := by scalar_tac
  apply spec_bind (u32_at_spec p 8#usize (by scalar_tac))
  intro wordSize size
  step as ⟨bodyLen, bodySize⟩
  split
  · have no : Pilot.u32 (bytes p) 8 ≠ p.val.length - 12 := by scalar_tac
    simp [spec_ok, unframe, no]
  have yesSize : Pilot.u32 (bytes p) 8 = p.val.length - 12 := by scalar_tac
  step as ⟨header, body, _, _, _, suffix⟩
  rw [unframe, ite_eq_left ⟨by simpa using fits, first ▸ yes, second ▸ yesProfile,
    by simpa using yesSize⟩]
  simp [bytes, suffix]

end NamedRoster.Frame
