module

public import Pilot
public import PilotBridge
public import RosterEncoding
public import FlatApplication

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

end Admission
