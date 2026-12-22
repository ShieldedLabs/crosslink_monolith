module

public import DisclosedVote
public import FlatPublic

/-!
# Comparing the actual roster bytes in two different files

A reviewer may have a raw signed batch and the v3 proof buffer for one
public statement. The two files lay out their members differently. This
check recovers the raw roster in order and compares its literal encoding
with the returned prefix. Equality of roots is never used to infer that
two members agree. A match does not verify the hints or proof body.
-/

@[expose] public section
namespace FlatContract.RosterComparison
open FlatSpec

/-- Return the roster only after checking the caller's pins and every
    disclosed signature. A caller may supply or accept the public bitmap. -/
def readRoster (ctx : Caller) (st data : Bytes) : Option Bytes := do
  let s ← ctx.read st
  let w ← Disclosed.parse s data
  if checkWitness s w then some (rosterBytes w.roster) else none

theorem readRoster_iff (ctx : Caller) (st data rows : Bytes) :
    readRoster ctx st data = some rows ↔
    ∃ (s : Statement) (w : Witness s),
      st = s.encode ∧ ctx.Matches s ∧ data = (Disclosed.batch s).encode w ∧
      ValidFatPointer s w ∧ rows = rosterBytes w.roster := by
  constructor
  · intro h
    unfold readRoster at h
    obtain ⟨s, header, h⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨w, batch, result⟩ := Option.bind_eq_some_iff.mp h
    obtain ⟨bytes, _, _, pins⟩ := (ctx.read_iff s st).mp header
    simp only [Option.ite_none_right_eq_some, Option.some.injEq, checkWitness_iff] at result
    exact ⟨s, w, bytes, pins, ((Disclosed.parse_iff ..).mp batch).2, result.1, result.2.symm⟩
  · rintro ⟨s, w, rfl, pins, rfl, ok, rfl⟩
    have read := (ctx.valid s ok).mpr pins
    have parse := (Disclosed.parse_iff s _ w).mpr ⟨ok.admission.size, rfl⟩
    simp [readRoster, read, parse, checkWitness_iff, ok]

theorem readRoster_some (ctx : Caller) (st data : Bytes) :
    (∃ rows, readRoster ctx st data = some rows) ↔
      Disclosed.check st data = true ∧ ∃ s, ctx.read st = some s := by
  simp only [readRoster_iff, Disclosed.check_iff]
  constructor
  · rintro ⟨_, s, w, rfl, pins, bytes, ok, _⟩
    exact ⟨⟨s, w, rfl, bytes, ok⟩, s, (ctx.valid s ok).mpr pins⟩
  · rintro ⟨⟨s, w, rfl, bytes, ok⟩, t, h⟩
    obtain ⟨eq, _, _, pins⟩ := (ctx.read_iff ..).mp h
    cases Statement.encode_injective eq
    exact ⟨_, _, w, rfl, pins, bytes, ok, rfl⟩

/-- Compare the values of the three regions returned by either reader.
    The caller retains all hint bytes and all remaining proof bytes. -/
def compareParts (ctx : Caller) (st data : Bytes)
    (parts : Option (Bytes × Bytes × Bytes)) : Option (Bytes × Bytes) := do
  let (rows, hints, rest) ← parts
  let expected ← readRoster ctx st data
  if expected = rows then some (hints, rest) else none

theorem compareParts_iff (ctx : Caller) (st data hints rest : Bytes)
    (parts : Option (Bytes × Bytes × Bytes)) :
    compareParts ctx st data parts = some (hints, rest) ↔
    ∃ rows, parts = some (rows, hints, rest) ∧ readRoster ctx st data = some rows := by
  cases parts with
  | none => simp [compareParts]
  | some entry =>
    rcases entry with ⟨rows, hs, body⟩
    cases hit : readRoster ctx st data with
    | none => simp [compareParts, hit]
    | some r =>
      by_cases equal : r = rows
      · subst r
        simp [compareParts, hit]
      · simp [compareParts, hit, equal, Ne.symm equal]

def check (ctx : Caller) (st data proof : Bytes) : Option (Bytes × Bytes) :=
  compareParts ctx st data (RosterReference.admit st proof)

/-- This is solely a condition on the application witness and the v3
    prefix. The certificate's cryptographic checks are separate. -/
def Aligned (ctx : Caller) (st data proof hints body : Bytes) : Prop :=
  ∃ (s : Statement) (w : Witness s),
    st = s.encode ∧ ctx.Matches s ∧ data = (Disclosed.batch s).encode w ∧
    ValidFatPointer s w ∧ proof = rosterBytes w.roster ++ hints ++ body ∧
    hints.length = 80 * s.signers.card ∧ proof.length ≤ 1048576

theorem check_iff (ctx : Caller) (st data proof hints body : Bytes) :
    check ctx st data proof = some (hints, body) ↔ Aligned ctx st data proof hints body := by
  rw [check, compareParts_iff]
  constructor
  · rintro ⟨rows, prefixOk, batchOk⟩
    obtain ⟨s, w, rfl, pins, bytes, ok, rfl⟩ := (readRoster_iff ..).mp batchOk
    rw [RosterReference.admit_iff, parts_iff] at prefixOk
    obtain ⟨t, _, same, eq, _, size, layout, cap⟩ := prefixOk
    cases Statement.encode_injective same
    exact ⟨s, w, rfl, pins, bytes, ok, eq.symm ▸ layout, size, cap⟩
  · rintro ⟨s, w, rfl, pins, bytes, ok, layout, size, cap⟩
    refine ⟨rosterBytes w.roster, ?_, (readRoster_iff ..).mpr ⟨s, w, rfl, pins, bytes, ok, rfl⟩⟩
    rw [RosterReference.admit_iff, parts_iff]
    exact ⟨s, w.roster, rfl, rfl, ok.admission, size, layout, cap⟩

theorem reject_iff (ctx : Caller) (st data proof : Bytes) :
    check ctx st data proof = none ↔ ¬ ∃ hints body, Aligned ctx st data proof hints body := by
  simp only [← check_iff, Option.eq_none_iff_forall_not_mem, Prod.forall, not_exists]
  rfl

/-- With the complete public statement fixed, equality is per member,
    including keys, order and stakes. The tagged witness has a different
    wire representation from the proof prefix. -/
theorem fixed_iff (s : Statement) (members : Roster s) (data tail hints body : Bytes) :
    check (Caller.fixed s) s.encode data (rosterBytes members ++ tail) = some (hints, body) ↔
    ∃ w : Witness s, data = (Disclosed.batch s).encode w ∧ ValidFatPointer s w ∧
      w.roster = members ∧ tail = hints ++ body ∧ hints.length = 80 * s.signers.card ∧
      (rosterBytes members ++ tail).length ≤ 1048576 := by
  rw [check_iff]
  constructor
  · rintro ⟨t, w, same, _, bytes, ok, layout, size, cap⟩
    cases Statement.encode_injective same
    rw [List.append_assoc] at layout
    obtain ⟨equal, exactTail⟩ := roster_unique s layout
    exact ⟨w, bytes, ok, equal.symm, exactTail, size, cap⟩
  · rintro ⟨w, bytes, ok, same, layout, size, cap⟩
    exact ⟨s, w, rfl, (Caller.fixed_iff ..).mpr rfl, bytes, ok, by rw [same, layout, List.append_assoc],
      size, cap⟩

/-- The fixed policy adds exactly one comparison. If the signer sets
    coincide it preserves every returned byte and every rejection. If
    they differ it rejects, even when the submitted roster is admissible. -/
theorem bitmap_policy (expected s : Statement) (data proof : Bytes) :
    check (Caller.fixed expected) s.encode data proof =
      if s.bitmap = expected.bitmap then
        check (Caller.submitted expected) s.encode data proof
      else none := by
  have both (hints body : Bytes) :
      check (Caller.fixed expected) s.encode data proof = some (hints, body) ↔
        s.bitmap = expected.bitmap ∧
          check (Caller.submitted expected) s.encode data proof = some (hints, body) := by
    rw [check_iff, check_iff]
    constructor
    · rintro ⟨t, w, bytes, pins, rest⟩
      cases Statement.encode_injective bytes
      have same := (Caller.fixed_iff ..).mp pins
      subst expected
      exact ⟨rfl, s, w, rfl, (Caller.submitted_iff ..).mpr ⟨rfl, rfl, rfl⟩, rest⟩
    · rintro ⟨mask, t, w, bytes, pins, rest⟩
      cases Statement.encode_injective bytes
      obtain ⟨vote, size, root⟩ := (Caller.submitted_iff ..).mp pins
      refine ⟨s, w, rfl, ?_, rest⟩
      refine ⟨vote, size, root, ?_⟩
      intro bitmap eq
      cases Option.some.inj eq
      exact mask
  apply Option.ext
  rintro ⟨hints, body⟩
  rw [both]
  split <;> rename_i guard <;> simp [guard]

/-- The byte-array driver tests all three sizes before constructing lists. -/
def checkArrays (ctx : Caller) (st data proof : ByteArray) : Option (Bytes × Bytes) :=
  if st.size = 238 ∧ data.size ≤ 6886614 ∧ proof.size ≤ 1048576 then
    check ctx st.data.toList data.data.toList proof.data.toList
  else none

theorem checkArrays_iff (ctx : Caller) (st data proof : ByteArray) (hints body : Bytes) :
    checkArrays ctx st data proof = some (hints, body) ↔
      Aligned ctx st.data.toList data.data.toList proof.data.toList hints body := by
  unfold checkArrays
  split
  · exact check_iff ..
  · rename_i bad
    refine iff_of_false (by simp) ?_
    rintro ⟨s, w, he, _, raw, ok, _, _, cap⟩
    have bound := Disclosed.size_of_acceptance ((Disclosed.check_iff ..).mpr ⟨s, w, he, raw, ok⟩)
    exact bad (by simpa only [Array.length_toList, ByteArray.size_data, and_assoc] using And.intro bound cap)

end FlatContract.RosterComparison
