module
import all Init.Control.State
import all Init.Control.Option
import all NativePositions
public import NativeOutcome
public import WhirEvents

/-! Split-cursor replay determines the complete sample stream and the
    ordered answer list. The bounds use the actual query count and never
    assume that the indices are distinct. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol FlatProtocol.Algebra MerkleFrontier
set_option maxHeartbeats 1200000

private theorem picks (d cap : Nat) (is out : List Nat) (c : Cursor)
    (room : out.length ≤ cap) (enough : cap ≤ out.length + is.length * (192/d))
    (inside : ∀ q ∈ out, q < 2^d) :
    ∃ qs, (PositionBits.bounded challenge (NativePositions.part d) d cap is out).run c =
      some (qs,TapeOod.draws is.length c) ∧ qs.length = cap ∧ ∀ q ∈ qs, q < 2^d := by
  induction is generalizing out c with
  | nil =>
    simp only [List.length_nil,Nat.zero_mul,Nat.add_zero] at enough
    exact ⟨out,rfl,by omega,inside⟩
  | cons i is ih =>
    have step : ∃ x, challenge.run c = some (x,TapeOod.advance c) := ⟨_,rfl⟩
    obtain ⟨x,draw⟩ := step
    let batch := PositionBits.indices x d (min (192/d) (cap-out.length))
    have size : (out ++ batch).length = out.length + min (192/d) (cap-out.length) := by
      simp [batch,PositionBits.indices]
    have full : cap ≤ (out ++ batch).length + is.length * (192/d) := by
      simp only [List.length_cons,Nat.succ_mul] at enough
      omega
    have bounds : ∀ q ∈ out ++ batch, q < 2^d := by
      refine List.forall_mem_append.mpr ⟨inside,?_⟩
      intro q h
      obtain ⟨j,_,rfl⟩ := List.mem_map.mp h
      exact Nat.mod_lt _ (Nat.pow_pos (by decide))
    obtain ⟨qs,h,len,bound⟩ := ih (out ++ batch) (TapeOod.advance c) (by omega) full bounds
    refine ⟨qs,?_,len,bound⟩
    simp only [PositionBits.bounded,NativePositions.part,pure_bind,StateT.run_bind,draw]
    exact h

theorem picked {v : FlatProtocol.Level} (depth : 0 < v.depth ∧ v.depth ≤ 64)
    {qs : List Nat} {c d : Cursor} (h : (FlatProtocol.positions v).run c = some (qs,d)) :
    qs.length = v.count ∧ (∀ q ∈ qs, q < 2^v.depth) ∧
    ∃ xs : Point, xs.length = NativePositions.draws v ∧ Delta c d (xs.map Event.challenge) := by
  rw [NativePositions.schedule v depth.1 depth.2] at h
  have full : v.count ≤ ([] : List Nat).length + (List.range' 0 (NativePositions.draws v)).length * (192/v.depth) := by
    rw [List.length_range',List.length_nil,Nat.zero_add]
    exact (PositionBits.draw_count _ _ (Nat.div_pos (by omega) depth.1)).1
  obtain ⟨xs,run,len,bound⟩ := picks v.depth v.count _ [] c (Nat.zero_le v.count) full (by simp)
  rw [h] at run
  obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Option.some.inj run)
  rw [List.length_range']
  exact ⟨len,bound,draws _ c⟩

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem answered {v : FlatProtocol.Level} {root : Bytes} {qs : List Nat} {c d : Cursor}
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (h : (openRows v root (v.folds == 6) qs).run c = some ((),d)) :
    ∃ rows, rows.length = qs.length ∧ d.events = .opening v qs rows :: c.events := by
  rw [ReaderOpening.reference_open v root qs nonempty inside] at h
  cases seen : (ReaderOpening.inspect takeBack v qs).run c with
  | none => simp [seen] at h
  | some a =>
    obtain ⟨⟨raw,top,hist⟩,e⟩ := a
    have ready := ((ReaderOpening.observe_exact v qs).lift _ _ _ seen).1
    by_cases ok : top = [(0,root)]
    · subst top
      simp [seen,guard] at h
      subst d
      exact ⟨qs.map (pick raw),by simp,by simp [ready.events]⟩
    · simp [seen,guard,ok,fail] at h

theorem ground {c d : Cursor} (h : grind.run c = some ((),d)) :
    ∃ n, d.events = .nonce n :: c.events := by
  by_cases fits : 24 ≤ c.front.length
  · simp [grind,takeFront,guard,fits] at h
    split at h <;> simp [fail] at h
    split at h <;> simp [fail] at h
    subst d
    exact ⟨_,rfl⟩
  · simp [grind,takeFront,guard,fits,fail] at h

end Compact.Portable.WhirTape
