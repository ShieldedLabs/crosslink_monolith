module
public import RustRoster
public import PilotDecoded
@[expose] public section

open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP Pilot

set_option maxHeartbeats 1000000

namespace RustPilot

def bytes (s : Slice U8) : List UInt8 := s.val.map fun x => UInt8.ofBitVec x.bv

@[simp] theorem bytes_length (s : Slice U8) : (bytes s).length = s.val.length := by
  simp [bytes]

theorem byte_eq (s : Slice U8) (i : Nat) (h : i < s.val.length) :
    byte (bytes s) i = s.val[i].val := by
  simp [byte, bytes, List.getElem?_eq_getElem h]

theorem byte_lt (s : List UInt8) (i : Nat) : byte s i < 256 :=
  UInt8.toNat_lt _

theorem u16_lt (s : List UInt8) (i : Nat) : u16 s i < 65536 := by
  unfold u16
  have := byte_lt s i
  have := byte_lt s (i+1)
  omega

theorem stake_lt (s : List UInt8) (i : Nat) : stake s i < 4294967296 := by
  unfold stake u32
  have := u16_lt s (52 * i + 48)
  have := u16_lt s (52 * i + 48 + 2)
  omega

theorem u16_at_spec (s : Slice U8) (i : Usize) (h : i.val + 1 < s.val.length) :
    RustRoster.u16_at s i ⦃ r => r.val = u16 (bytes s) i.val ⦄ := by
  unfold RustRoster.u16_at
  step as ⟨x, hx⟩
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro x' h'
  step as ⟨j, hj⟩
  step as ⟨y, hy⟩
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro y' hy'
  step as ⟨m, hm⟩
  step as ⟨r, hr⟩
  simp [u16, byte_eq s _ (by omega : i.val < s.val.length), byte_eq s _ h,
    hr, h', hm, hy', hy, hx, hj]

theorem stake_spec (p : Slice U8) (i : Usize) (hi : i.val < 1024)
    (hp : 52 * i.val + 52 ≤ p.val.length) :
    RustRoster.stake p i ⦃ r => r.val = stake (bytes p) i.val ⦄ := by
  unfold RustRoster.stake
  step as ⟨base, hb⟩
  step as ⟨off, ho⟩
  apply spec_bind (u16_at_spec _ _ (by omega))
  intro lo hl
  have hlb := u16_lt (bytes p) off.val
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro x hx
  step as ⟨off', ho'⟩
  apply spec_bind (u16_at_spec _ _ (by omega))
  intro high hh
  have hhb := u16_lt (bytes p) off'.val
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro y hy
  step as ⟨m, hm⟩
  step as ⟨r, hr⟩
  simp [stake, u32, hr, hx, hm, hy, hh, hl, ho', ho, hb]

theorem selected_spec (s : Slice U8) (i : Usize) (hs : s.val.length = 238)
    (hi : i.val < 1024) :
    RustRoster.selected s i ⦃ b => (b = true ↔ selected (bytes s) i.val) ⦄ := by
  unfold RustRoster.selected
  step as ⟨q, hq⟩
  step as ⟨j, hj⟩
  step as ⟨x, hx⟩
  step as ⟨r, hr⟩
  step as ⟨y, hy⟩
  step as ⟨z, hz⟩
  have bound : 78 + i.val / 8 < s.val.length := by omega
  rw [decide_eq_true_eq, show z = 1#u8 ↔ z.val = 1 from ⟨by rintro rfl; rfl, fun h => UScalar.eq_of_val_eq h⟩]
  simp [hz, UScalar.val_and, Nat.and_one_is_mod, hy, hr, hx, hj, hq, selected,
    Nat.testBit_eq_decide_div_mod_eq, Nat.shiftRight_eq_div_pow, byte_eq s _ bound]

end RustPilot
