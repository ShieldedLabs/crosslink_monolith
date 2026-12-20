module

public import FlatRoster

@[expose] public section

/-!
# Flat v3 statement and roster admission

A successful admission reserves space for the hints and returns the first
offset after them. It says nothing about their contents, the roster root,
the vote digest, signatures or the proof that follows. No recursive format
is admitted by this interface as a *verified* certificate.
-/

namespace RosterSpec

/-- Little-endian interpretation. Length is part of the wire type. -/
def le : List UInt8 → Nat
  | [] => 0
  | x :: xs => x.toNat + 256 * le xs

/-- Read a field of at most `width` bytes. The admission predicate separately
    requires all accessed fields to be complete. -/
def read (bs : List UInt8) (offset width : Nat) : Nat :=
  le ((bs.drop offset).take width)

/-- Only the fields relevant to roster admission. The vote and commitment
    bytes are retained by the eventual full verifier. -/
def input (statement proof : List UInt8) : FlatRoster.Input where
  seats := read statement 76 2
  height := read statement 64 8
  precommit := (read statement 72 4).testBit 31
  key := fun i => read proof (52*i) 48
  stake := fun i => Fin.ofNat _ (read proof (52*i+48) 4)
  bitmap := fun w => Fin.ofNat _ (read statement (78+4*w) 4)

/-- A bounded proof buffer, a complete statement, an admissible ordered
    roster, and exactly one reserved hint slot per selected position. -/
def Admits (statement proof : List UInt8) (used : Nat) : Prop :=
  statement.length = 238 ∧ proof.length ≤ 1048576 ∧
  FlatRoster.Valid (input statement proof) ∧
  used = 52 * (input statement proof).seats +
         80 * (FlatRoster.signers (input statement proof)).card ∧
  used ≤ proof.length

theorem le_lt (bs : List UInt8) : le bs < 256 ^ bs.length := by
  induction bs with
  | nil => simp [le]
  | cons b bs ih =>
    have hb : b.toNat < 256 := b.toNat_lt
    rw [le, List.length_cons, pow_succ]
    omega

theorem read_lt (bs : List UInt8) (offset width : Nat) :
    read bs offset width < 256 ^ width := by
  apply (le_lt _).trans_le
  exact Nat.pow_le_pow_right (by decide) (by simp)

theorem le_injective {a b : List UInt8} (h : a.length = b.length) :
    le a = le b ↔ a = b := by
  refine ⟨?_, congrArg le⟩
  induction a generalizing b with
  | nil => cases b <;> simp_all
  | cons x xs ih =>
    cases b with
    | nil => simp at h
    | cons y ys =>
      intro e
      have hx : x.toNat < 256 := x.toNat_lt
      have hy : y.toNat < 256 := y.toNat_lt
      simp only [le] at e
      have keys : x = y := UInt8.toNat_inj.mp (by omega)
      rw [keys, ih (by simpa using h) (by omega)]

/-- The input is the concatenation of the three regions. The prefix
    ends after one entire hint for each selected roster position. -/
def Parts (s p rows hints body : List UInt8) : Prop :=
  Admits s p (rows.length + hints.length) ∧
  rows.length = 52 * (input s p).seats ∧ p = rows ++ hints ++ body

end RosterSpec
