module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all NativePositions
import all WhirPicked
public import WhirMovement

/-! Exact nonce, challenge and opening cursor movement. The old root
    remains bound when the next digest has already been absorbed. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open FlatSpec FlatProtocol WhirTape
set_option maxHeartbeats 1300000

variable {v : FlatProtocol.Level} {roots : Roots} {c b d f : Cursor} {root : Bytes}

theorem travelPositions {qs : List Nat} (depth : 0 < v.depth ∧ v.depth ≤ 64)
    (count : 0 < v.count) (h : (FlatProtocol.positions v).run c = some (qs,d)) :
    Travel roots c d := by
  rw [NativePositions.schedule v depth.1 depth.2] at h
  have full : v.count ≤ ([] : List Nat).length +
      (List.range' 0 (NativePositions.draws v)).length * (192/v.depth) := by
    rw [List.length_range',List.length_nil,Nat.zero_add]
    exact (PositionBits.draw_count _ _ (Nat.div_pos (by omega) depth.1)).1
  obtain ⟨xs,run,_⟩ := WhirTape.picks v.depth v.count _ [] c
    (Nat.zero_le v.count) full (by simp)
  rw [h] at run
  rw [(Prod.mk.inj (Option.some.inj run)).2]
  apply travelDraws _ _ (.inr _)
  apply Nat.pos_of_ne_zero
  intro no
  rw [no,Nat.zero_mul,List.length_nil] at full
  omega

theorem travelVisit (clean : c.ground = none)
    (depth : 0 < v.depth ∧ v.depth ≤ 64) (count : 0 < v.count)
    (key : roots v.remaining = root)
    (run : (visit v root).run c = some ((),f)) : Travel roots c f := by
  obtain ⟨q,h⟩ := capture depth count run
  obtain ⟨b,d,e,hg,nonce,hp,_,mix,ho,answer⟩ := h.checked
  have poses := travelPositions (roots := roots) depth count hp
  have useMix : Travel roots d e := by
    split at mix
    · rw [mix.2]
      exact ⟨⟨[],.nil⟩,poses.2⟩
    · have step : ∃ x, challenge.run d = some (x,TapeOod.advance d) := ⟨_,rfl⟩
      obtain ⟨x,eq⟩ := step
      rw [mix] at eq
      rw [(Prod.mk.inj (Option.some.inj eq)).2]
      exact ⟨⟨_,.cons (.sample rfl) .nil⟩,rfl⟩
  rw [←key] at ho
  obtain ⟨⟨es,path⟩,clear⟩ := poses.then_ useMix
  exact ⟨⟨_,.cons (.grind17 clean hg nonce) (path.append (.cons (.rows clear ho answer) .nil))⟩,
    (TapeSchedule.zero_rows _ _ _ _ _ _ _ ho).2.2 clear⟩

end Compact.Portable.WhirFlow
