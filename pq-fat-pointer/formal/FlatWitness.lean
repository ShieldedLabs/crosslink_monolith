module

public import FlatApplication
public import RosterEncoding

/-!
# Checking the application witness directly

This executable specification receives the signatures themselves. It is
useful as an independent check on fixtures. A proof verifier instead receives
a compact certificate and must work without the signatures.
-/

@[expose] public section
namespace FlatSpec

variable (s : Statement) (w : Witness s)

def checkAdmission (r : Roster s) : Bool :=
  decide (s.vote.height.val ≠ 0) && s.vote.round.val.testBit 31 &&
  decide (1 ≤ s.seats.val ∧ s.seats.val ≤ 1024) &&
  (List.range 1024).all (fun i => !s.selected i || decide (i < s.seats.val)) &&
  (List.finRange s.seats.val).all (fun i => decide (0 < (r i).stake.val)) &&
  decide (List.ofFn fun i => (r i).key).Nodup &&
  decide (2 * totalStake r < 3 * signedStake r)

theorem checkAdmission_iff (r : Roster s) : checkAdmission s r = true ↔ Admissible s r := by
  simp only [checkAdmission, Bool.and_eq_true, Bool.or_eq_true, Bool.not_eq_true',
    List.all_eq_true, List.mem_range, List.mem_finRange, true_implies,
    decide_eq_true_eq, List.nodup_ofFn]
  constructor
  · rintro ⟨⟨⟨⟨⟨⟨h, phase⟩, size⟩, bits⟩, weights⟩, keys⟩, strict⟩
    exact ⟨⟨h, phase⟩, size,
      fun i hi mark => (bits i hi).resolve_left (by simp [mark]), weights, keys, strict⟩
  · intro h
    refine ⟨⟨⟨⟨⟨h.vote, h.size⟩, ?_⟩, h.positive⟩, h.distinct⟩, h.quorum⟩
    intro i hi
    cases bit : s.selected i with
    | true => exact Or.inr (h.highBits i hi bit)
    | false => exact Or.inl rfl

def checkSlot (i : Fin s.seats.val) : Bool :=
  match w.signatureAt i with
  | none => !s.selected i.val
  | some σ =>
    let key := (w.roster i).key
    s.selected i.val && SignatureSpec.valid key.val (s.vote.message key).val σ.val

theorem checkSlot_iff (i : Fin s.seats.val) : checkSlot s w i = true ↔ SignatureAt s w i := by
  unfold checkSlot SignatureAt
  cases w.signatureAt i <;> simp only [Bool.not_eq_true', Bool.and_eq_true, Signed.iff_check]

def checkWitness : Bool :=
  checkAdmission s w.roster && decide (rosterDigest w.roster = s.rosterRoot) &&
  (List.finRange s.seats.val).all (checkSlot s w)

theorem checkWitness_iff : checkWitness s w = true ↔ ValidFatPointer s w := by
  simp only [checkWitness, Bool.and_eq_true, checkAdmission_iff, decide_eq_true_eq,
    List.all_eq_true, List.mem_finRange, true_implies, checkSlot_iff]
  exact ⟨fun ⟨⟨a, b⟩, c⟩ => ⟨a, b, c⟩, fun h => ⟨⟨h.admission, h.commitment⟩, h.signatures⟩⟩

/-- An honest application witness passes admission for its own roster and
    any suffix with exactly enough space or more, within the proof limit.
    This theorem does not assert that the suffix verifies. -/
theorem ValidFatPointer.admits (h : ValidFatPointer s w)
    (tail : Bytes) (room : 80 * s.signers.card ≤ tail.length)
    (cap : 52 * s.seats.val + tail.length ≤ 1048576) :
    RosterSpec.Admits s.encode (rosterBytes w.roster ++ tail)
      (52 * s.seats.val + 80 * s.signers.card) :=
  (admits_iff s w.roster tail _).mpr ⟨h.admission, rfl, room, cap⟩

end FlatSpec
