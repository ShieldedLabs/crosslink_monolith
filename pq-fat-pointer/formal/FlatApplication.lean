module

public import FlatStatement
public import ApplicationHash
public import SignatureSpec

/-!
# The meaning of one flat BLINCS-128 fat pointer

The caller fixes the complete expected statement. A witness supplies one
ordered roster and exactly the signatures selected by its bitmap. Neither a
proof format nor a proof-system verifier appears in this relation.

A true statement alone makes no claim about consensus finality, the
authority of the supplied roster, knowledge of secret keys, or recursion.
-/

@[expose] public section
namespace FlatSpec

abbrev Digest := Octets 32
abbrev Signature := Octets 6656

/-- These exact UTF-8 byte strings are part of the existing application.
    They are distinct even though all three operations use derive_key. -/
def voteDomain := "crosslink_zkp_epoch 2026-12-18 identity v1".toUTF8.toList
def leafDomain := "crosslink_zkp_epoch 2026-12-18 roster leaf v1".toUTF8.toList
def branchDomain := "crosslink_zkp_epoch 2026-12-18 roster node v1".toUTF8.toList

def Vote.identity (v : Vote) : Digest :=
  ⟨ApplicationHash.derive voteDomain (voteWire v).val, ApplicationHash.derive_length ..⟩

/-- Each signature binds the full vote to the signer's 48-byte public key. -/
def Vote.message (v : Vote) (key : Octets 48) : Digest :=
  ⟨ApplicationHash.keyed v.identity.val key.val, ApplicationHash.keyed_length ..⟩

/-- The commitment widens the 32-bit stake to eight little-endian bytes.
    The public proof prefix uses only four bytes for the same stake. -/
def Member.leafInput (m : Member) : Bytes :=
  m.key.val ++ littleEndian 8 m.stake.val

def Member.leaf (m : Member) : Digest :=
  ⟨ApplicationHash.derive leafDomain m.leafInput, ApplicationHash.derive_length ..⟩

def branch (left right : Digest) : Digest :=
  ⟨ApplicationHash.derive branchDomain (left.val ++ right.val), ApplicationHash.derive_length ..⟩

def padding : Digest := ⟨List.replicate 32 0, by simp⟩

/-- Leaves outside the actual roster are zero digests. No member can sign
    or contribute stake from such a position, because positions have type
    `Fin s.seats.val`. The left subtree always precedes the right subtree. -/
def subtree {s : Statement} (r : Roster s) : Nat → Nat → Digest
  | 0, start => if hi : start < s.seats.val then (r ⟨start, hi⟩).leaf else padding
  | d+1, start => branch (subtree r d start) (subtree r d (start + 2^d))

def rosterDigest {s : Statement} (r : Roster s) : Digest :=
  subtree r (Nat.clog 2 s.seats.val) 0

structure Witness (s : Statement) where
  roster : Roster s
  signatureAt : Fin s.seats.val → Option Signature

/-- The reconstructed hypertree root must equal the root in the key. -/
def Signed (vote : Vote) (key : Octets 48) (signature : Signature) : Prop :=
  SignatureSpec.signedRoot key (vote.message key) signature = SignatureSpec.publicRoot key

def SignatureAt (s : Statement) (w : Witness s) (i : Fin s.seats.val) : Prop :=
  match w.signatureAt i with
  | none => s.selected i.val = false
  | some σ => s.selected i.val = true ∧ Signed s.vote (w.roster i).key σ

/-- The application relation to audit. Every selected position signs
    the same vote. All roster members contribute to the denominator. -/
structure ValidFatPointer (s : Statement) (w : Witness s) : Prop where
  admission : Admissible s w.roster
  commitment : rosterDigest w.roster = s.rosterRoot
  signatures : ∀ i, SignatureAt s w i

/-- Language of true public statements, independent of witness encoding. -/
def TrueStatement (s : Statement) : Prop := ∃ w, ValidFatPointer s w

variable {s : Statement} {w : Witness s}

theorem Signed.iff_check (v : Vote) (k : Octets 48) (σ : Signature) :
    Signed v k σ ↔ SignatureSpec.valid k.val (v.message k).val σ.val = true := by
  rw [SignatureSpec.valid_iff]
  constructor
  · exact fun h => ⟨k.property, (v.message k).property, σ.property, h⟩
  · rintro ⟨_, _, _, h⟩
    exact h

theorem ValidFatPointer.selected_iff (h : ValidFatPointer s w) (i : Fin s.seats.val) :
    i ∈ s.signers ↔ (w.signatureAt i).isSome = true := by
  have ok := h.signatures i
  unfold SignatureAt at ok
  cases e : w.signatureAt i <;> rw [e] at ok
  · simp [Statement.signers, show s.selected i.val = false from ok]
  · simp [Statement.signers, ok.1]

theorem ValidFatPointer.signed (h : ValidFatPointer s w)
    (i : Fin s.seats.val) (hi : i ∈ s.signers) :
    ∃ σ, w.signatureAt i = some σ ∧ Signed s.vote (w.roster i).key σ := by
  have ok := h.signatures i
  have present := (h.selected_iff i).mp hi
  unfold SignatureAt at ok
  cases e : w.signatureAt i <;> rw [e] at ok present
  · contradiction
  · exact ⟨_, rfl, ok.2⟩

theorem ValidFatPointer.distinct (h : ValidFatPointer s w)
    {i j : Fin s.seats.val} (hne : i ≠ j) :
    (w.roster i).key ≠ (w.roster j).key :=
  fun same => hne (h.admission.distinct same)

theorem ValidFatPointer.has_signature (h : ValidFatPointer s w) :
    ∃ i ∈ s.signers, ∃ σ, w.signatureAt i = some σ ∧ Signed s.vote (w.roster i).key σ := by
  obtain ⟨i, hi⟩ := h.admission.signers_nonempty
  exact ⟨i, hi, h.signed i hi⟩

/-- Bound the complete tree and show the chosen height is minimal,
    including the singleton and all non-power-of-two rosters. -/
theorem tree_height {r : Roster s} (h : Admissible s r) :
    let d := Nat.clog 2 s.seats.val
    d ≤ 10 ∧ s.seats.val ≤ 2^d ∧ ∀ j < d, 2^j < s.seats.val := by
  refine ⟨Nat.clog_le_of_le_pow h.size.2, Nat.le_pow_clog (by decide) _, ?_⟩
  exact fun j hj => lt_of_not_ge fun fits => (Nat.not_le_of_gt hj) (Nat.clog_le_of_le_pow fits)

end FlatSpec
