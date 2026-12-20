module

public import Pilot
public import PilotBridge
public import RosterEncoding
public import FlatApplication
public import FlatRosterComparison

/-!
# Admission of a single flat roster prefix

Both executable paths meet the same specification independently. The
theorems agree and typed compare their results for every representable
pair of input buffers without assuming an honest or well-formed input.
The Rust side is the Aeneas model extracted from verification/rust.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.WP RustPilot

namespace Admission

/-- Total correctness of the extracted function on arbitrary machine slices.
    The machine result is zero precisely on rejection. A positive value
    identifies the first byte after the last reserved hint. -/
theorem rust_correct (s p : Slice U8) :
    RustRoster.prefix_len s p ⦃ r => ∀ used : Nat,
      RosterSpec.Admits (bytes s) (bytes p) used ↔ r.val = used ∧ 0 < used ⦄ := by
  apply spec_mono (prefix_len_spec s p)
  intro r h used
  exact (PilotBridge.admits_iff _ _ _).symm.trans (h used)

/-- The same statement starting from finite lists. Only the lengths must
    be representable as Rust slice lengths. -/
theorem rust_bytes (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustRoster.prefix_len (asSlice s hs) (asSlice p hp) ⦃ r => ∀ used : Nat,
      RosterSpec.Admits s p used ↔ r.val = used ∧ 0 < used ⦄ := by
  simpa only [bytes_asSlice] using rust_correct (asSlice s hs) (asSlice p hp)

/-- Zero cannot name the end of an admissible roster. -/
theorem rust_rejects (s p : Slice U8) :
    RustRoster.prefix_len s p ⦃ r => (r.val = 0 ↔
      ¬ ∃ used, RosterSpec.Admits (bytes s) (bytes p) used) ⦄ := by
  apply spec_mono (rust_correct s p)
  intro r h
  constructor
  · rintro hz ⟨used, accepted⟩
    have := (h used).mp accepted
    omega
  · exact fun missing => Nat.eq_zero_of_not_pos fun pos =>
      missing ⟨r.val, (h r.val).mpr ⟨rfl, pos⟩⟩

/-- Reject or return *the same* offset after reserved hints. File operations
    and authentication of the admitted data are outside this result. -/
theorem agree (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustRoster.prefix_len (asSlice s hs) (asSlice p hp) ⦃ r =>
      RosterReference.check s p = if r.val = 0 then none else some r.val ⦄ := by
  apply spec_mono (rust_bytes s p hs hp)
  intro r h
  split
  · rename_i zero
    apply (RosterReference.check_none_iff s p).mpr
    rintro ⟨used, accepted⟩
    have := (h used).mp accepted
    omega
  · exact (RosterReference.check_iff s p r.val).mpr
      ((h _).mpr ⟨rfl, by omega⟩)

open FlatSpec

/-- On arbitrary representable buffers, both the extracted result and
    the independent checker correspond to the full typed admission rule.
    This specifies even a rejected buffer without a parser precondition. -/
theorem typed (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustRoster.prefix_len (asSlice s hs) (asSlice p hp) ⦃ r => ∀ used : Nat,
      let valid := ∃ (st : Statement) (rows : Roster st) (rest : Bytes),
        s = st.encode ∧ p = rosterBytes rows ++ rest ∧
        Admissible st rows ∧ used = 52 * st.seats.val + 80 * st.signers.card ∧
        80 * st.signers.card ≤ rest.length ∧ p.length ≤ 1048576
      (r.val = used ∧ 0 < used ↔ valid) ∧
        (RosterReference.check s p = some used ↔ valid) ⦄ := by
  apply spec_mono (rust_bytes s p hs hp)
  intro r h used
  exact ⟨(h used).symm.trans (decode_admission ..),
    (RosterReference.check_iff ..).trans (decode_admission ..)⟩

/-- The encoded roster of a valid witness passes with any sufficiently
    long tail within the size cap. The tail must have room for all hints.
    Hint and suffix contents are unconstrained. Proof verification is separate. -/
theorem on_witness {s : Statement} {w : Witness s} (valid : ValidFatPointer s w)
    (tail : Bytes) (slots : 80 * s.signers.card ≤ tail.length)
    (cap : 52 * s.seats.val + tail.length ≤ 1048576)
    (hs : s.encode.length ≤ Usize.max)
    (hp : (rosterBytes w.roster ++ tail).length ≤ Usize.max) :
    RustRoster.prefix_len (asSlice s.encode hs) (asSlice (rosterBytes w.roster ++ tail) hp)
      ⦃ r => r.val = 52 * s.seats.val + 80 * s.signers.card ∧
        RosterReference.check s.encode (rosterBytes w.roster ++ tail) = some r.val ⦄ := by
  have h := (admits_iff s w.roster tail _).mpr ⟨valid.admission, rfl, slots, cap⟩
  apply spec_mono (rust_bytes _ _ hs hp)
  intro r ok
  have offset := ((ok _).mp h).1
  exact ⟨offset, (RosterReference.check_iff ..).mpr (offset.symm ▸ h)⟩

/-- Every representable input has a normal result. This equality uses
    the same executable adapter as the direct extracted-model tests. -/
theorem execute_agrees (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustPilot.execute s p hs hp = some ((RosterReference.check s p).getD 0) := by
  obtain ⟨r, normal, correct⟩ := RustPilot.execute_correct s p hs hp
  rw [normal]
  have same : ∀ k, RosterReference.check s p = some k ↔ r = k ∧ 0 < k :=
    fun k => (RosterReference.check_iff ..).trans
      ((PilotBridge.admits_iff ..).symm.trans (correct k))
  cases h : RosterReference.check s p with
  | none =>
    have zero : r = 0 := Nat.eq_zero_of_not_pos (fun pos =>
      (by simpa only [h, reduceCtorEq] using ((same r).mpr ⟨rfl, pos⟩ : RosterReference.check s p = some r)))
    exact congrArg some zero
  | some k => exact congrArg some ((same k).mp h).1

/-- Compare the two ways of splitting the proof. The independent reader
    removes the roster first. The Rust pilot separates the body first. -/
theorem parts_eq (s p : List UInt8) (k : Nat)
    (ok : ∀ j : Nat, Pilot.Admits s p j ↔ k = j ∧ 0 < j) :
    RustPilot.partition s p k = RosterReference.admit s p := by
  have lengths : ∀ j, RosterReference.check s p = some j ↔ k = j ∧ 0 < j :=
    fun j => (RosterReference.check_iff ..).trans ((PilotBridge.admits_iff ..).symm.trans (ok j))
  by_cases zero : k = 0
  · have no : RosterReference.check s p = none := by
      rw [Option.eq_none_iff_forall_not_mem]
      intro n hit
      have := (lengths n).mp hit
      omega
    simp [RustPilot.partition, RosterReference.admit, no, zero]
  · have pos := Nat.pos_of_ne_zero zero
    have bound : 52 * Pilot.u16 s 76 ≤ k := by
      obtain ⟨_, _, _, _, _, _, _, _, _, _, size, _⟩ := (ok k).mpr ⟨rfl, pos⟩
      omega
    have hit := (lengths k).mpr ⟨rfl, pos⟩
    simp only [RustPilot.partition, zero, ↓reduceIte, RosterReference.admit, hit,
      Option.map_some, RosterReference.roster_width, PilotBridge.read_two]
    simp only [List.take_take, min_eq_left bound, List.take_drop, Nat.add_sub_of_le bound]

/-- No panic or divergence is an admissible way to reject. For a
    successful result, compare each returned slice byte for byte. -/
theorem admit_agrees (s p : List UInt8) (hs : s.length ≤ Usize.max)
    (hp : p.length ≤ Usize.max) :
    RustRoster.admit (asSlice s hs) (asSlice p hp) ⦃ out =>
      RustPilot.readParts out = RosterReference.admit s p ⦄ := by
  apply spec_mono (RustPilot.admit_spec (asSlice s hs) (asSlice p hp))
  intro out post
  simp only [bytes_asSlice] at post
  obtain ⟨k, ok, same⟩ := post
  exact same.trans (parts_eq s p k ok)

/-- The Rust translation passes exactly three regions to its caller.
    Normal rejection excludes every possible admissible prefix. Both
    directions hold without any assumption of valid statement syntax. -/
theorem admit_typed (s p : List UInt8) (hs : s.length ≤ Usize.max)
    (hp : p.length ≤ Usize.max) :
    RustRoster.admit (asSlice s hs) (asSlice p hp) ⦃ out =>
      (out = none ↔ ¬ ∃ used, RosterSpec.Admits s p used) ∧
      ∀ rows hints body : Bytes, RustPilot.readParts out = some (rows, hints, body) ↔
        ∃ (st : Statement) (r : Roster st),
          s = st.encode ∧ rows = rosterBytes r ∧ Admissible st r ∧
          hints.length = 80 * st.signers.card ∧ p = rows ++ hints ++ body ∧
          p.length ≤ 1048576 ⦄ := by
  apply spec_mono (admit_agrees s p hs hp)
  intro out same
  constructor
  · rw [← RosterReference.admit_none_iff, ← same]
    cases out <;> simp [RustPilot.readParts]
  · intro rows hints body
    rw [same, RosterReference.admit_iff, parts_iff]

/-- On the direct test adapter, a normal rejection is `some none`. -/
theorem executeParts_agrees (s p : List UInt8) (hs : s.length ≤ Usize.max)
    (hp : p.length ≤ Usize.max) :
    RustPilot.executeParts s p hs hp = some (RosterReference.admit s p) := by
  obtain ⟨k, returned, ok⟩ := RustPilot.executeParts_correct s p hs hp
  rw [returned, parts_eq _ _ _ ok]

/-- Both generated functions reduce to normal rejection under an invalid
    length. This proof uses just the first branches of the generated
    program. Elapsed time and allocation traces are outside the theorem. -/
theorem bad_lengths (s p : Slice U8) (bad : s.val.length ≠ 238 ∨ 1048576 < p.val.length) :
    RustRoster.prefix_len s p = Aeneas.Std.Result.ok 0#usize ∧
      RustRoster.admit s p = Aeneas.Std.Result.ok none := by
  have stop : RustRoster.prefix_len s p = Aeneas.Std.Result.ok 0#usize := by
    unfold RustRoster.prefix_len
    dsimp only
    split
    · rfl
    split
    · rfl
    exfalso
    scalar_tac
  refine ⟨stop, ?_⟩
  simp [RustRoster.admit, stop]

/-- A reviewer with a raw batch can use the regions returned by Rust.
    The caller comparison and every signature check are performed in
    Lean. This statement gives no authentication of hints or proof body. -/
theorem compare_rosters (ctx : FlatContract.Caller) (s p batch : Bytes)
    (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustRoster.admit (asSlice s hs) (asSlice p hp) ⦃ out =>
      let result := FlatContract.RosterComparison.compareParts ctx s batch (RustPilot.readParts out)
      result = FlatContract.RosterComparison.check ctx s batch p ∧
      (result = none ↔ ¬ ∃ h b, FlatContract.RosterComparison.Aligned ctx s batch p h b) ∧
      ∀ hints body, result = some (hints, body) ↔
        FlatContract.RosterComparison.Aligned ctx s batch p hints body ⦄ := by
  apply spec_mono (admit_agrees s p hs hp)
  intro out same
  rw [same]
  exact ⟨rfl, FlatContract.RosterComparison.reject_iff .., fun _ _ =>
    FlatContract.RosterComparison.check_iff ..⟩

end Admission
