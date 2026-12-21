module

public import RosterSpec

/-!
# Public bytes of one flat Crosslink certificate

These are the fields the caller pins. Each wire field has exactly one
encoding. Well-formed binary data may still be an invalid vote or roster.
No validity decision is hidden inside the codecs.
-/

@[expose] public section
namespace FlatSpec

abbrev Bytes := List UInt8
abbrev Octets (n : Nat) := {bs : Bytes // bs.length = n}
abbrev Unsigned (n : Nat) := Fin (256 ^ n)

/-- Least significant byte first. The type of a wire field bounds the value. -/
def littleEndian : Nat → Nat → Bytes
  | 0, _ => []
  | n+1, x => UInt8.ofNat x :: littleEndian n (x / 256)

@[simp] theorem littleEndian_length (n x : Nat) : (littleEndian n x).length = n := by
  induction n generalizing x <;> simp_all [littleEndian]

theorem littleEndian_read {n x : Nat} (h : x < 256 ^ n) :
    RosterSpec.le (littleEndian n x) = x := by
  induction n generalizing x with
  | zero => simp [littleEndian, RosterSpec.le]; simp at h; omega
  | succ n ih =>
    rw [pow_succ] at h
    rw [littleEndian, RosterSpec.le, ih ((Nat.div_lt_iff_lt_mul (by decide)).mpr h)]
    exact Nat.mod_add_div x 256

/-- This equivalence proves both directions, including canonical re-encoding. -/
def unsigned (n : Nat) : Unsigned n ≃ Octets n where
  toFun x := ⟨littleEndian n x.val, littleEndian_length ..⟩
  invFun b := ⟨RosterSpec.le b.val, by simpa [b.property] using RosterSpec.le_lt b.val⟩
  left_inv x := Fin.ext (littleEndian_read x.isLt)
  right_inv b := by
    apply Subtype.ext
    apply (RosterSpec.le_injective ((littleEndian_length _ _).trans b.property.symm)).mp
    exact littleEndian_read (by simpa [b.property] using RosterSpec.le_lt b.val)

def join (m n : Nat) : Octets m × Octets n ≃ Octets (m+n) where
  toFun p := ⟨p.1.val ++ p.2.val, by simp [p.1.property, p.2.property]⟩
  invFun bs := (⟨bs.val.take m, by simp [bs.property]⟩,
                ⟨bs.val.drop m, by simp [bs.property]⟩)
  left_inv := by
    rintro ⟨⟨xs, hx⟩, ⟨ys, hy⟩⟩
    subst m n
    simp
  right_inv bs := Subtype.ext (List.take_append_drop m bs.val)

/-- Combine two fixed-width fields without tags or length prefixes. -/
def fields {A B : Type} {m n : Nat} (a : A ≃ Octets m) (b : B ≃ Octets n) :
    A × B ≃ Octets (m+n) :=
  (a.prodCongr b).trans (join m n)

def octets (n : Nat) : Octets n ≃ Octets n := Equiv.refl _

structure Vote where
  namespaceId : Octets 32
  tfcHash : Octets 32
  height : Unsigned 8
  round : Unsigned 4

structure Statement where
  vote : Vote
  seats : Unsigned 2
  bitmap : Octets 128
  rosterRoot : Octets 32

structure Member where
  key : Octets 48
  stake : Unsigned 4

def voteWire : Vote ≃ Octets 76 :=
  let layout := fields (octets 32) (fields (octets 32) (fields (unsigned 8) (unsigned 4)))
  { toFun v := layout (v.namespaceId, v.tfcHash, v.height, v.round)
    invFun b := let (ns, hash, height, round) := layout.symm b; ⟨ns, hash, height, round⟩
    left_inv v := by simp
    right_inv b := by simp }

def statementWire : Statement ≃ Octets 238 :=
  let layout := fields voteWire (fields (unsigned 2) (fields (octets 128) (octets 32)))
  { toFun s := layout (s.vote, s.seats, s.bitmap, s.rosterRoot)
    invFun b := let (v, n, mask, root) := layout.symm b; ⟨v, n, mask, root⟩
    left_inv s := by simp
    right_inv b := by simp }

def memberWire : Member ≃ Octets 52 :=
  let layout := fields (octets 48) (unsigned 4)
  { toFun m := layout (m.key, m.stake)
    invFun b := let (key, stake) := layout.symm b; ⟨key, stake⟩
    left_inv m := by simp
    right_inv b := by simp }

def Statement.encode (s : Statement) : Bytes := (statementWire s).val

def decodeStatement (bs : Bytes) : Option Statement :=
  if h : bs.length = 238 then some (statementWire.symm ⟨bs, h⟩) else none

@[simp] theorem Statement.encode_length (s : Statement) : s.encode.length = 238 :=
  (statementWire s).property

theorem decode_iff (bs : Bytes) (s : Statement) :
    decodeStatement bs = some s ↔ bs = s.encode := by
  unfold decodeStatement
  split
  · rename_i h
    rw [Option.some.injEq, Equiv.symm_apply_eq]
    exact Subtype.ext_iff
  · rename_i h
    exact iff_of_false (by simp) (fun e => h (e ▸ s.encode_length))

theorem decode_none_iff (bs : Bytes) :
    decodeStatement bs = none ↔ bs.length ≠ 238 := by
  simp [decodeStatement]

theorem Statement.encode_injective : Function.Injective Statement.encode :=
  fun _ _ h => statementWire.injective (Subtype.ext h)

/-- The high round bit identifies a precommit. The caller still has to
    supply the namespace, hash, height and round expected by consensus. -/
def Vote.wellFormed (v : Vote) : Prop :=
  v.height.val ≠ 0 ∧ v.round.val.testBit 31 = true

def Statement.selected (s : Statement) (i : Nat) : Bool :=
  (s.bitmap.val.getD (i/8) 0).toNat.testBit (i%8)

abbrev Roster (s : Statement) := Fin s.seats.val → Member

/-- All rows are disclosed in position order, including non-signers. -/
def rosterBytes {s : Statement} (r : Roster s) : Bytes :=
  (List.ofFn fun i => (memberWire (r i)).val).flatten

/-- A finite subset of actual positions. The separate high-bit rule prevents
    a bitmap from naming nonexistent positions. -/
def Statement.signers (s : Statement) : Finset (Fin s.seats.val) :=
  Finset.univ.filter fun i => s.selected i.val

def totalStake {s : Statement} (r : Roster s) : Nat :=
  ∑ i, (r i).stake.val

def signedStake {s : Statement} (r : Roster s) : Nat :=
  ∑ i ∈ s.signers, (r i).stake.val

/-- Exactly the structural requirements on one vote. The commitment and
    signatures are separate obligations of the full application relation. -/
structure Admissible (s : Statement) (r : Roster s) : Prop where
  vote : s.vote.wellFormed
  size : 1 ≤ s.seats.val ∧ s.seats.val ≤ 1024
  highBits : ∀ i < 1024, s.selected i = true → i < s.seats.val
  positive : ∀ i, 0 < (r i).stake.val
  distinct : Function.Injective fun i => (r i).key
  quorum : 2 * totalStake r < 3 * signedStake r

theorem Admissible.signers_nonempty {s : Statement} {r : Roster s} (h : Admissible s r) :
    s.signers.Nonempty := by
  by_contra none
  have hz : signedStake r = 0 := by
    simp [signedStake, Finset.not_nonempty_iff_eq_empty.mp none]
  have := h.quorum
  omega

end FlatSpec
