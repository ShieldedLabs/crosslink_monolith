module
import all Init.Control.State
public import TapeScalar

/-!
Fixed-width digest acquisition in the native transcript. A commitment
comes from the front and produces two scalar observations. A Merkle
sibling comes from the back and is never absorbed. Either read rejects
a short input before returning an updated window.
-/

@[expose] public section
namespace Compact.Portable.TapeDigest
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol
open TapeCursor

set_option maxHeartbeats 900000

abbrev Digest := Aeneas.Std.Array U8 32#usize
abbrev Triple := U64 × U64 × U64
abbrev Root := Digest × (Triple × Triple) × Slice U8

def triple (t : Triple) : TapeScalar.Limbs :=
  (t.1.val, t.2.1.val, t.2.2.val)

def rootBytes (r : Root) : Bytes × (TapeScalar.Limbs × TapeScalar.Limbs) × Bytes :=
  (bytes r.1.to_slice, (triple r.2.1.1, triple r.2.1.2), bytes r.2.2)

def siblingBytes (r : Digest × Slice U8) : Bytes × Bytes :=
  (bytes r.1.to_slice, bytes r.2)

/-- Each observation has two real words and a zero high limb. -/
def halves (d : Bytes) : TapeScalar.Limbs × TapeScalar.Limbs :=
  ((low 8 d, low 8 (d.drop 8), 0), (low 8 (d.drop 16), low 8 (d.drop 24), 0))

def rootModel (p : Bytes) : Option (Bytes × (TapeScalar.Limbs × TapeScalar.Limbs) × Bytes) :=
  (cutFront p 32).map fun (d, rest) => (d, halves d, rest)

/-- The internal fixed-array copy is called only on a complete token. -/
theorem copy_digest (p : Slice U8) (size : (bytes p).length = 32) :
    RustRoster.tape_digest p ⦃ d => bytes d.to_slice = bytes p ⦄ := by
  rw [bytes_length] at size
  unfold RustRoster.tape_digest
  step as ⟨s, back, hs, hb⟩
  step as ⟨r, hr⟩
  simp [bytes, hb, hr, size]

theorem sibling (p : Slice U8) :
    RustRoster.tape_sibling p ⦃ out => out.map siblingBytes = cutBack (bytes p) 32 ⦄ := by
  unfold RustRoster.tape_sibling
  apply spec_bind (back p 32#usize)
  intro o h
  change o.map pairBytes = cutBack (bytes p) 32 at h
  rw [← h]
  rcases o with _ | ⟨token,rest⟩
  · simp [spec_ok]
  have size : (bytes token).length = 32 := by
    unfold cutBack at h
    split at h
    · rename_i enough
      simp only [Option.map_some, pairBytes, Option.some.injEq, Prod.mk.injEq] at h
      rw [h.1, List.length_drop]
      omega
    · contradiction
  dsimp only
  apply spec_bind (copy_digest token size)
  intro d hd
  simp [siblingBytes, pairBytes, hd]

private theorem full_word (p : Slice U8) (enough : 8 ≤ (bytes p).length) :
    RustRoster.tape_word p ⦃ o =>
      o.map TapeScalar.wordBytes = some (low 8 (bytes p), (bytes p).drop 8) ⦄ := by
  apply spec_mono (TapeScalar.word p)
  intro out h
  rw [h, TapeScalar.wordModel, ite_eq_left enough]

/-- All four reads are total after the front size check. The observations
    and the returned digest are formed from the very same bytes. -/
theorem root (p : Slice U8) :
    RustRoster.tape_root p ⦃ out => out.map rootBytes = rootModel (bytes p) ⦄ := by
  unfold RustRoster.tape_root rootModel
  apply spec_bind (front p 32#usize)
  intro o h
  change o.map pairBytes = cutFront (bytes p) 32 at h
  rw [← h]
  rcases o with _ | ⟨token,rest⟩
  · simp [spec_ok]
  have size : (bytes token).length = 32 := by
    unfold cutFront at h
    split at h
    · rename_i enough
      simp only [Option.map_some, pairBytes, Option.some.injEq, Prod.mk.injEq] at h
      rw [h.1, List.length_take, Nat.min_eq_left enough]
    · contradiction
  dsimp only
  apply spec_bind (full_word token (by omega))
  rintro (_ | ⟨a,t1⟩) h1
  · contradiction
  simp only [Option.map_some, TapeScalar.wordBytes, Option.some.injEq, Prod.mk.injEq] at h1
  dsimp only
  apply spec_bind (full_word t1 (by rw [h1.2, List.length_drop, size]; decide))
  rintro (_ | ⟨b,t2⟩) h2
  · contradiction
  simp only [Option.map_some, TapeScalar.wordBytes, Option.some.injEq, Prod.mk.injEq] at h2
  dsimp only
  apply spec_bind (full_word t2 (by rw [h2.2,h1.2,List.drop_drop,List.length_drop,size]; decide))
  rintro (_ | ⟨c,t3⟩) h3
  · contradiction
  simp only [Option.map_some, TapeScalar.wordBytes, Option.some.injEq, Prod.mk.injEq] at h3
  dsimp only
  apply spec_bind (full_word t3 (by
    rw [h3.2,h2.2,h1.2,List.drop_drop,List.drop_drop,List.length_drop,size]))
  rintro (_ | ⟨d,t4⟩) h4
  · contradiction
  simp only [Option.map_some, TapeScalar.wordBytes, Option.some.injEq, Prod.mk.injEq] at h4
  dsimp only
  apply spec_bind (copy_digest token size)
  intro digest copied
  simp [rootBytes, triple, pairBytes, copied, halves, h1.1, h2.1, h3.1, h4.1,
    h3.2, h2.2, h1.2, List.drop_drop]

/-- The native scalar serialization is three little-endian words. -/
def slot (x : TapeScalar.Limbs) : Bytes :=
  littleEndian 8 x.1 ++ littleEndian 8 x.2.1 ++ littleEndian 8 x.2.2

def padded (part : Bytes) : Bytes := part ++ List.replicate 8 0

private theorem word_roundtrip (d : Bytes) (size : 8 ≤ d.length) :
    littleEndian 8 (low 8 d) = d.take 8 := by
  have h : (d.take 8).length = 8 := by rw [List.length_take, Nat.min_eq_left size]
  apply (RosterSpec.le_injective ((littleEndian_length ..).trans h.symm)).mp
  apply littleEndian_read
  simpa only [low, h] using RosterSpec.le_lt (d.take 8)

/-- Byte-for-byte order and padding of the observations, including zero
    high words. No injectivity assumption about the transcript hash. -/
theorem ordered_slots (d : Bytes) (size : d.length = 32) :
    slot (halves d).1 = padded (d.take 16) ∧
    slot (halves d).2 = padded (d.drop 16) := by
  have zero : littleEndian 8 0 = List.replicate 8 0 := by rfl
  simp only [slot, halves, padded, word_roundtrip d (by omega),
    word_roundtrip (d.drop 8) (by rw [List.length_drop, size]; decide),
    word_roundtrip (d.drop 16) (by rw [List.length_drop, size]; decide),
    word_roundtrip (d.drop 24) (by rw [List.length_drop, size]), zero]
  have join (p : Bytes) : p.take 8 ++ (p.drop 8).take 8 = p.take 16 := by
    rw [show 16 = 8+8 by rfl, List.take_add]
  rw [join, show d.drop 24 = (d.drop 16).drop 8 by rw [List.drop_drop], join,
    List.take_of_length_le (show (d.drop 16).length ≤ 16 by rw [List.length_drop,size])]
  exact ⟨rfl,rfl⟩

theorem short (p : Slice U8) (size : (bytes p).length < 32) :
    (RustRoster.tape_root p ⦃ out => out = none ⦄) ∧
    (RustRoster.tape_sibling p ⦃ out => out = none ⦄) := by
  have small := Nat.not_le.mpr size
  constructor
  · apply spec_mono (root p)
    intro out h
    rw [rootModel, cutFront, ite_eq_right small] at h
    simpa using h
  · apply spec_mono (sibling p)
    intro out h
    rw [cutBack, ite_eq_right small] at h
    simpa using h

/-- Given a matching cursor and the next front budget, the independent
    reader records the exact digest and absorbs the serialized extracted
    triples in the same order. The sponge here is the reference sponge. -/
theorem read_root (p : Slice U8) (c : Cursor)
    (window : bytes p = c.front ++ c.back.reverse) (budget : 32 ≤ c.front.length) :
    RustRoster.tape_root p ⦃ out =>
      ∃ (d : Bytes) (a b : TapeScalar.Limbs) (next : Cursor),
        out.map rootBytes = some (d, (a,b), next.front ++ next.back.reverse) ∧
        d.length = 32 ∧ readRoot.run c = some (d,next) ∧
        next.events = .digest d :: c.events ∧
        next.sponge = absorb (absorb c.sponge (slot a)) (slot b) ∧
        next.back = c.back ∧ next.ground = c.ground ⦄ := by
  apply spec_mono (root p)
  intro out h
  let d := c.front.take 32
  have size : d.length = 32 := by rw [List.length_take, Nat.min_eq_left budget]
  have slots := ordered_slots d size
  let next := {c with
    front := c.front.drop 32
    sponge := absorb (absorb c.sponge (padded (d.take 16))) (padded (d.drop 16))
    events := .digest d :: c.events}
  refine ⟨d,(halves d).1,(halves d).2,next,?_,size,?_,rfl,?_,rfl,rfl⟩
  · rw [h, rootModel, cutFront, ite_eq_left (by rw [window, List.length_append]; omega),
      window, List.take_append_of_le_length budget, List.drop_append_of_le_length budget]
    rfl
  · simp [readRoot, takeFront, guard, budget, d, next, padded]
  · rw [slots.1, slots.2]

/-- A back token keeps its original wire order. Reading it changes no
    reference sponge, event, cached challenge or front byte. -/
theorem read_sibling (p : Slice U8) (c : Cursor)
    (window : bytes p = c.front ++ c.back.reverse) (budget : 32 ≤ c.back.length) :
    RustRoster.tape_sibling p ⦃ out =>
      ∃ (d : Bytes) (next : Cursor),
        out.map siblingBytes = some (d, next.front ++ next.back.reverse) ∧
        d.length = 32 ∧ (takeBack 32).run c = some (d,next) ∧
        next = {c with back := c.back.drop 32} ⦄ := by
  apply spec_mono (sibling p)
  intro out h
  let d := (c.back.take 32).reverse
  have size : d.length = 32 := by
    rw [List.length_reverse, List.length_take, Nat.min_eq_left budget]
  refine ⟨d,{c with back := c.back.drop 32},?_,size,?_,rfl⟩
  · rw [h, ← size, cut_back_iff]
    change bytes p = (c.front ++ (c.back.drop d.length).reverse) ++ d
    rw [window, size, List.append_assoc]
    unfold d
    rw [← List.reverse_append, List.take_append_drop]
  · simp [takeBack, guard, budget, d]

end Compact.Portable.TapeDigest
