module
public import Pilot

@[expose] public section
namespace NamedRoster

abbrev Bytes := List UInt8

/-- The name occupies exactly the last 32 bytes of the 88-byte row. -/
def finalizer (rows : Bytes) (i : Nat) : Bytes :=
  (rows.drop (88 * i + 56)).take 32

theorem finalizer_length (rows : Bytes) (i : Nat)
    (fits : 88 * (i + 1) ≤ rows.length) : (finalizer rows i).length = 32 := by
  simp only [finalizer, List.length_take, List.length_drop]
  omega

private theorem finalizer_byte (rows : Bytes) (i k : Nat) (offset : k < 32) :
    Pilot.byte (finalizer rows i) k = Pilot.byte rows (88 * i + 56 + k) := by
  simp [Pilot.byte, finalizer, offset, List.getElem?_drop]

theorem same_finalizer_iff (rows : Bytes) (i j : Nat)
    (hi : 88 * (i + 1) ≤ rows.length) (hj : 88 * (j + 1) ≤ rows.length) :
    Pilot.sameFinalizer rows i j ↔ finalizer rows i = finalizer rows j := by
  constructor
  · intro equal
    apply List.ext_getElem (by rw [finalizer_length _ _ hi, finalizer_length _ _ hj])
    intro k h₁ h₂
    have offset : k < 32 := by rwa [finalizer_length _ _ hi] at h₁
    have bytes := equal (56 + k) (by omega) (by omega)
    rw [← Nat.add_assoc, ← Nat.add_assoc, ← finalizer_byte rows i k offset,
      ← finalizer_byte rows j k offset] at bytes
    apply UInt8.toNat_inj.mp
    simpa [Pilot.byte, List.getElem?_eq_getElem h₁, List.getElem?_eq_getElem h₂] using bytes
  · intro equal k lo bound
    have offset : k - 56 < 32 := by omega
    have e := congrArg (fun r => Pilot.byte r (k - 56)) equal
    rw [finalizer_byte rows i _ offset, finalizer_byte rows j _ offset] at e
    simpa only [Nat.add_assoc, show 56 + (k - 56) = k by omega] using e

open Aeneas Aeneas.Std Aeneas.Std.WP RustPilot

/-- On arbitrary machine slices the Rust reader returns normally. Its
    exact byte partition is determined by the admission predicate. -/
theorem admit (statement payload : Slice U8) :
    RustRoster.admit statement payload ⦃ out =>
      (∀ k, Pilot.Admits (bytes statement) (bytes payload) k ↔
        0 < k ∧ k ≤ (bytes payload).length ∧
          readParts out = partition (bytes statement) (bytes payload) k) ∧
      (out = none ↔ ∀ k, ¬ Pilot.Admits (bytes statement) (bytes payload) k) ⦄ := by
  apply spec_mono (admit_spec statement payload)
  intro out h
  obtain ⟨used, exactOffset, exactParts⟩ := h
  have parts_nonempty {k : Nat} (pos : 0 < k) :
      partition (bytes statement) (bytes payload) k ≠ none := by
    simp [partition, Nat.ne_of_gt pos]
  have bodyLength {k : Nat} (pos : 0 < k) :
      (partition (bytes statement) (bytes payload) k).map (fun x => x.2.2.length) =
        some ((bytes payload).length - k) := by
    simp [partition, Nat.ne_of_gt pos]
  constructor
  · intro k
    constructor
    · intro accepted
      obtain ⟨rfl, positive⟩ := (exactOffset k).mp accepted
      exact ⟨positive, accepted.2.2.2.2.2.2.2.2.2.2.2, exactParts⟩
    · intro ⟨positive, within, same⟩
      have ok : 0 < used := by
        by_contra! zero
        have eq : used = 0 := by omega
        rw [exactParts, eq] at same
        exact (parts_nonempty positive) (same.symm.trans (by simp [partition]))
      have accepted := (exactOffset used).mpr ⟨rfl, ok⟩
      have fits : used ≤ (bytes payload).length := accepted.2.2.2.2.2.2.2.2.2.2.2
      rw [exactParts] at same
      have eq := congrArg (fun v => v.map (fun x => x.2.2.length)) same
      rw [bodyLength ok, bodyLength positive, Option.some.injEq] at eq
      exact (exactOffset k).mpr ⟨by omega, positive⟩
  · constructor
    · intro absent k accepted
      obtain ⟨rfl, positive⟩ := (exactOffset k).mp accepted
      exact parts_nonempty positive (exactParts.symm.trans (by simp [readParts, absent]))
    · intro noneAccepted
      have zero : used = 0 := by
        by_contra nonzero
        exact noneAccepted _ ((exactOffset _).mpr ⟨rfl, Nat.pos_of_ne_zero nonzero⟩)
      rw [zero] at exactParts
      cases out <;> simp [partition, readParts] at exactParts ⊢

end NamedRoster
