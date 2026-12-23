module
public import NamedRosterTree

@[expose] public section
namespace NamedRoster.Read
open Aeneas Aeneas.Std Aeneas.Std.WP RustPilot

def hasHeight (statement : Bytes) : Bool :=
  (List.range 8).any fun j => Pilot.byte statement (64 + j) != 0

def clearTail (statement : Bytes) (n : Nat) : Bool :=
  (List.range (1024 - n)).all fun i => decide (¬ Pilot.selected statement (n + i))

def offset (statement payload : Bytes) : Option Nat :=
  let n := Pilot.u16 statement 76
  let used := 88 * n + 80 * Pilot.count statement n
  if statement.length = 238 ∧ payload.length ≤ 1048576 ∧
      hasHeight statement = true ∧ 128 ≤ Pilot.byte statement 75 ∧
      0 < n ∧ n ≤ 1024 ∧ clearTail statement n = true ∧
      Tree.validRows payload n = true ∧
      3 * Pilot.signed statement payload n > 2 * Pilot.total payload n ∧ used ≤ payload.length
  then some used
  else none

def parts (statement payload : Bytes) : Option (Bytes × Bytes × Bytes) :=
  (offset statement payload).bind (partition statement payload)

theorem clearTail_iff (statement : Bytes) (n : Nat) :
    clearTail statement n = true ↔ ∀ i, n ≤ i → i < 1024 → ¬ Pilot.selected statement i := by
  simp only [clearTail, List.all_eq_true, List.mem_range, decide_eq_true_eq]
  constructor
  · intro check i first last
    have hit := check (i - n) (by omega)
    rwa [Nat.add_sub_of_le first] at hit
  · intro check i hi
    exact check (n + i) (by omega) (by omega)

theorem offset_iff (statement payload : Bytes) (used : Nat) :
    offset statement payload = some used ↔ Pilot.Admits statement payload used := by
  unfold offset
  dsimp only
  constructor
  · split
    · rename_i checked
      rintro ⟨rfl⟩
      obtain ⟨sl, pl, hh, flag, lo, hi, tail, rows, quorum, fits⟩ := checked
      obtain ⟨stakes, names⟩ := (Tree.validRows_iff payload _ (by omega)).mp rows
      exact ⟨sl, pl, by simpa [hasHeight, List.any_eq_true] using hh, flag, lo, hi,
        (clearTail_iff _ _).mp tail, stakes, names, quorum, rfl, fits⟩
    · simp
  · intro accepted
    obtain ⟨sl, pl, hh, flag, lo, hi, tail, stakes, names, quorum, calculation, fits⟩ := accepted
    rw [ite_eq_left, calculation]
    exact ⟨sl, pl, by simpa [hasHeight, List.any_eq_true] using hh, flag, lo, hi,
      (clearTail_iff _ _).mpr tail, (Tree.validRows_iff payload _ (by omega)).mpr ⟨stakes, names⟩,
      quorum, by omega⟩

theorem agrees (statement payload : Slice U8) :
    RustRoster.admit statement payload ⦃ out =>
      readParts out = parts (bytes statement) (bytes payload) ⦄ := by
  apply spec_mono (admit_spec statement payload)
  rintro out ⟨used, checked, part⟩
  rw [part, parts]
  by_cases empty : used = 0
  · by_cases hit : offset (bytes statement) (bytes payload) = none
    · simp [hit, partition, empty]
    · cases caseOffset : offset (bytes statement) (bytes payload) with
      | none => exact False.elim (hit caseOffset)
      | some k =>
        obtain ⟨eq, positive⟩ := (checked k).mp ((offset_iff _ _ _).mp caseOffset)
        omega
  · have accepted : Pilot.Admits (bytes statement) (bytes payload) used :=
      (checked used).mpr ⟨rfl, Nat.pos_of_ne_zero empty⟩
    rw [(offset_iff _ _ _).mpr accepted]
    rfl

end NamedRoster.Read
