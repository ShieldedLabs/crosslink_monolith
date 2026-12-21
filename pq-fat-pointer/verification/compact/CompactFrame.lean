module

public import FlatProtocol
public import RosterEncoding

/-!
An independent v4 reader for public requests. It compares two four-byte
words, checks the little-endian length, and returns the exact suffix. No
Aeneas imports, witness or proof-generation routines enter the decision.
-/

@[expose] public section
namespace Compact
open FlatSpec FlatContract FlatProtocol

def lengths (s p : Nat) : Bool :=
  decide (s = 238 ∧ p ≤ 1048576 ∧ 12 ≤ p)

def configOK (c : Config) : Bool :=
  decide (c.version = 4 ∧ c.profile = 1 ∧ c.parameters = [1, 1, 0, 0])

theorem config_iff (c : Config) : configOK c = true ↔ c = cfg := by
  cases c
  rw [configOK, decide_eq_true_eq]
  exact (Config.mk.injEq ..).symm.to_iff

def unframe (p : Bytes) : Option Bytes :=
  if 12 ≤ p.length ∧ p.take 4 = [67,70,80,4] ∧ (p.drop 4).take 4 = [1,1,0,0] ∧
      RosterSpec.read p 8 4 = p.length - 12
  then some (p.drop 12)
  else none

theorem frame_encoding (b : Body) :
    encode b = [67,70,80,4] ++ ([1,1,0,0] ++ (littleEndian 4 b.1.val ++ b.2.val)) :=
  rfl

private theorem decompose (p : Bytes) :
    p = p.take 4 ++ ((p.drop 4).take 4 ++ ((p.drop 8).take 4 ++ p.drop 12)) := by
  conv => lhs; rw [← List.take_append_drop 4 p]
  congr 1
  conv => lhs; rw [← List.take_append_drop 4 (p.drop 4), List.drop_drop]
  congr 1
  exact (List.take_append_drop 4 (p.drop 8)).symm.trans (by rw [List.drop_drop])

theorem read_encoded (b : Body) : unframe (encode b) = some b.2.val := by
  have len := frame_size b
  let xs := littleEndian 4 b.1.val
  have size : xs.length = 4 := littleEndian_length ..
  have take : (xs ++ b.2.val).take 4 = xs := by
    have h := List.take_left (l₁ := xs) (l₂ := b.2.val)
    rwa [size] at h
  have drop : (xs ++ b.2.val).drop 4 = b.2.val := by
    have h := List.drop_left (l₁ := xs) (l₂ := b.2.val)
    rwa [size] at h
  have word : RosterSpec.read (encode b) 8 4 = b.1.val := by
    change RosterSpec.le ((xs ++ b.2.val).take 4) = b.1.val
    rw [take]
    exact littleEndian_read b.1.isLt
  rw [unframe, ite_eq_left ⟨by omega, rfl, rfl, by omega⟩]
  exact congrArg some drop

/-- Successful reads are exactly full canonical frames, in both directions. -/
theorem unframe_iff (p data : Bytes) :
    unframe p = some data ↔ ∃ b : Body, p = encode b ∧ data = b.2.val := by
  constructor
  · unfold unframe
    split
    · rename_i h
      obtain ⟨len, a, b, w⟩ := h
      intro out
      let field : Octets 4 := ⟨(p.drop 8).take 4, by
        simp only [List.length_take, List.length_drop]; omega⟩
      let n := (unsigned 4).symm field
      have wh : n.val = p.length - 12 := w
      let content : Octets n.val := ⟨p.drop 12, by rw [List.length_drop, wh]⟩
      refine ⟨⟨n, content⟩, ?_, (Option.some.inj out).symm⟩
      have bytes : littleEndian 4 n.val = (p.drop 8).take 4 :=
        congrArg Subtype.val ((unsigned 4).apply_symm_apply field)
      rw [frame_encoding]
      change p = [67,70,80,4] ++ ([1,1,0,0] ++ (littleEndian 4 n.val ++ p.drop 12))
      rw [bytes, ← a, ← b]
      exact decompose p
    · simp
  · rintro ⟨b, rfl, rfl⟩
    exact read_encoded b

theorem root_field (s : Statement) : s.encode.drop 206 = s.rosterRoot.val := by
  rw [statement_bytes, ← List.append_assoc, ← List.append_assoc]
  have size : ((voteWire s.vote).val ++ littleEndian 2 s.seats.val ++ s.bitmap.val).length = 206 :=
    by simp [(voteWire s.vote).property, s.bitmap.property]
  exact size ▸ List.drop_left

end Compact
