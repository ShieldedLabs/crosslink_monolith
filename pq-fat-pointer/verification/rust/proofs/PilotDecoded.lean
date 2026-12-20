module
public import Mathlib.Algebra.BigOperators.Group.Finset.Basic

/-!
# Meaning of the portable Rust admission check

This interface contains only mathematical functions on input bytes. It lets a
client use the correspondence theorem without using any Aeneas definitions
in the specification. The check consumes the advertised roster and hint slots.
It neither authenticates the roster nor validates any signature or proof.
-/

@[expose] public section
namespace Pilot

def byte (b : List UInt8) (j : Nat) : Nat := (b[j]?.getD 0).toNat
def u16 (b : List UInt8) (j : Nat) : Nat := byte b j + 256 * byte b (j + 1)
def u32 (b : List UInt8) (j : Nat) : Nat := u16 b j + 65536 * u16 b (j + 2)
def selected (s : List UInt8) (i : Nat) : Prop := (byte s (78 + i / 8)).testBit (i % 8)
instance (s : List UInt8) (i : Nat) : Decidable (selected s i) := by
  unfold selected
  infer_instance
def stake (p : List UInt8) (i : Nat) : Nat := u32 p (52 * i + 48)
def sameKey (p : List UInt8) (i j : Nat) : Prop :=
  ∀ k < 48, byte p (52 * i + k) = byte p (52 * j + k)
def signed (s p : List UInt8) (n : Nat) : Nat :=
  ∑ i ∈ Finset.range n, if selected s i then stake p i else 0
def total (p : List UInt8) (n : Nat) : Nat := ∑ i ∈ Finset.range n, stake p i
def count (s : List UInt8) (n : Nat) : Nat :=
  ∑ i ∈ Finset.range n, if selected s i then 1 else 0

/-- Exactly the roster checks and prefix size. The caller must still check
the commitment, hints and remaining proof bytes. -/
def Admits (s p : List UInt8) (used : Nat) : Prop :=
  let n := u16 s 76
  s.length = 238 ∧ p.length ≤ 1048576 ∧
  (∃ j < 8, byte s (64 + j) ≠ 0) ∧ byte s 75 ≥ 128 ∧
  0 < n ∧ n ≤ 1024 ∧ (∀ i, n ≤ i → i < 1024 → ¬ selected s i) ∧
  (∀ i < n, stake p i ≠ 0) ∧ (∀ i < n, ∀ j < i, ¬ sameKey p i j) ∧
  3 * signed s p n > 2 * total p n ∧
  used = 52 * n + 80 * count s n ∧ used ≤ p.length

end Pilot
