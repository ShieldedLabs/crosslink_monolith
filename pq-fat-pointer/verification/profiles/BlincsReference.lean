module

public import FlatSuite
public import DisclosedVote

/-!
# BLINCS-128 correspondence and suite selection for disclosed inputs

Suite names are caller-side labels. No wire identifiers are assigned.
The disclosed batch includes the signatures. It is not a compact proof.
-/

@[expose] public section
namespace FlatSuite
open FlatSpec

def blincs128 : Suite where
  keyBytes := 48
  signatureBytes := 6656
  verify k m σ := SignatureSpec.signedRoot k m σ = SignatureSpec.publicRoot k

def row128 (r : Member) : Row blincs128 := ⟨r.key, r.stake⟩

theorem row128_wire (r : Member) :
    (rowWire blincs128 (row128 r)).val = (memberWire r).val := rfl

theorem subtree128 {n : Nat} (r : Fin n → Member) (depth start : Nat) :
    FlatSuite.subtree (fun i => row128 (r i)) depth start = FlatSpec.subtree r depth start := by
  induction depth generalizing start with
  | zero =>
    rw [FlatSuite.subtree, FlatSpec.subtree]
    split <;> rfl
  | succ d ih =>
    rw [FlatSuite.subtree, FlatSpec.subtree, ih, ih]

/-- Both directions preserve the entire ordered roster and every slot,
    including absent signatures and invalid witnesses. -/
def witness128 (s : Statement) : Witness s ≃ Evidence blincs128 s where
  toFun w := ⟨fun i => row128 (w.roster i), w.signatureAt⟩
  invFun w := ⟨fun i => ⟨(w.roster i).key, (w.roster i).stake⟩, w.signatureAt⟩
  left_inv _ := rfl
  right_inv _ := rfl

theorem valid128 (s : Statement) (w : Witness s) :
    Valid (witness128 s w) ↔ ValidFatPointer s w := by
  have comm : root (witness128 s w).roster = rosterDigest w.roster :=
    subtree128 w.roster _ _
  have slot (i : Fin s.seats.val) :
      Slot (witness128 s w) i ↔ SignatureAt s w i := by
    unfold Slot SignatureAt
    rw [show (witness128 s w).signatureAt i = w.signatureAt i from rfl]
    cases w.signatureAt i <;> exact Iff.rfl
  constructor
  · intro h
    obtain ⟨vote, lo, hi, bits⟩ := h.header
    exact ⟨⟨vote, ⟨lo, hi⟩, bits, h.positive, h.distinct, h.quorum⟩,
      comm.symm.trans h.commitment, fun i => (slot i).mp (h.signatures i)⟩
  · intro h
    exact ⟨FlatContract.header_of_valid h, h.admission.positive, h.admission.distinct,
      h.admission.quorum, comm.trans h.commitment, fun i => (slot i).mpr (h.signatures i)⟩

theorem truth128 (st : Bytes) :
    TrueBytes blincs128 st ↔ FlatContract.TrueBytes st := by
  constructor
  · rintro ⟨s, w, hs, ok⟩
    obtain ⟨v, rfl⟩ := (witness128 s).surjective w
    exact ⟨s, hs, v, (valid128 s v).mp ok⟩
  · rintro ⟨s, hs, v, ok⟩
    exact ⟨s, witness128 s v, hs, (valid128 s v).mpr ok⟩

theorem full128 :
    ∃ (s : Statement) (w : Evidence blincs128 s), s.seats.val = 1024 ∧
      s.signers.card = 1024 ∧ Valid w := by
  obtain ⟨s, w, seats, signers, ok⟩ := FlatSpec.valid_nonempty
  exact ⟨s, witness128 s w, seats, signers, (valid128 s w).mpr ((checkWitness_iff ..).mp ok)⟩

/-- Only the reference suite has a specified decoder and checker. -/
inductive Name where
  | blincs128
  | slincs160
  | unknown
deriving DecidableEq

def check (expected submitted : Name) (st data : ByteArray) : Bool :=
  match expected, submitted with
  | .blincs128, .blincs128 => Disclosed.checkArrays st data
  | _, _ => false

theorem check_iff (expected submitted : Name) (st data : ByteArray) :
    check expected submitted st data = true ↔
      expected = .blincs128 ∧ submitted = expected ∧
      ∃ (s : Statement) (w : Witness s),
        st.data.toList = s.encode ∧ data.data.toList = (Disclosed.batch s).encode w ∧
        Valid (witness128 s w) := by
  cases expected <;> cases submitted <;> simp [check, Disclosed.checkArrays_iff, valid128]

theorem rejects_mismatch {expected submitted : Name} (ne : submitted ≠ expected)
    (st data : ByteArray) : check expected submitted st data = false := by
  cases expected <;> cases submitted <;> simp_all [check]

theorem disabled160 (submitted : Name) (st data : ByteArray) :
    check .slincs160 submitted st data = false := by
  cases submitted <;> rfl

end FlatSuite
