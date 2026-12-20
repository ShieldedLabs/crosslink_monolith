module

public import Pilot
public import PilotBridge
public import RosterConformance

/-!
# Admission of a single flat roster prefix

Both executable paths meet the same specification independently. The
last theorem then compares their results for every representable pair of
input buffers, without a well-formedness or honest-generation premise.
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

/-- Reject or return *the same* exact consumed length. File operations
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

end Admission
