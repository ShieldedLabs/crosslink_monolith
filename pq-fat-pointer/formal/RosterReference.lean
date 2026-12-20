module

/-!
Executable flat roster admission. This module uses only Lean's prelude.
The input lists are already in memory. `RosterCli` caps reads from files.
Admission stops before any commitment, signature or other proof checks.
-/

@[expose] public section
namespace RosterReference

/-- Read a little-endian unsigned integer, starting with the most significant
    byte of the slice and accumulating in unbounded natural numbers. -/
def little (bytes : List UInt8) : Nat :=
  bytes.foldr (fun byte acc => acc * 256 + byte.toNat) 0

/-- Direct byte addressing for a position in the 128-byte signer bitmap. -/
def marked (statement : List UInt8) (i : Nat) : Bool :=
  (statement.getD (78 + i / 8) 0).toNat.testBit (i % 8)

def clearAfter (statement : List UInt8) (seats : Nat) : Bool :=
  (List.range' seats (1024 - seats)).all fun i => !marked statement i

structure Row where
  key : List UInt8
  stake : Nat
  signer : Bool

/-- Walk the roster in order, consuming 52 bytes per row. The caller checks
    the entire row region fits before entering this loop. -/
def rows (statement : List UInt8) (start : Nat) (proof : List UInt8) : Nat → List Row
  | 0 => []
  | n + 1 =>
    { key := proof.take 48
      stake := little ((proof.drop 48).take 4)
      signer := marked statement start } ::
      rows statement (start + 1) (proof.drop 52) n

/-- Return the end of the opaque hints if all stake and key checks pass.
    Keys are compared as byte strings, including those of non-signers. -/
def admitRows (entries : List Row) (proofSize : Nat) : Option Nat :=
  if entries.all (fun row => decide (0 < row.stake)) ∧ (entries.map Row.key).Nodup then
    let signers := entries.filter Row.signer
    let total := (entries.map Row.stake).sum
    let signed := (signers.map Row.stake).sum
    let used := 52 * entries.length + 80 * signers.length
    if 2 * total < 3 * signed ∧ used ≤ proofSize then some used else none
  else none

/-- Check the fixed-width statement and the roster prefix. The high bit of
    the round marks a precommit. The namespace, vote hash, commitment, hints
    and proof suffix are opaque at this stage. A successful result is the
    number of proof bytes occupied by the roster and hints together. -/
def check (statement proof : List UInt8) : Option Nat :=
  let size := proof.length
  if statement.length = 238 ∧ size ≤ 1048576 then
    let n := little ((statement.drop 76).take 2)
    if 0 < n ∧ n ≤ 1024 ∧ 52 * n ≤ size ∧
        0 < little ((statement.drop 64).take 8) ∧
        (statement.getD 75 0).toNat.testBit 7 ∧ clearAfter statement n then
      admitRows (rows statement 0 proof n) size
    else none
  else none

/-- Split an admitted proof into the ordered roster, opaque hints and
    exact remainder. Take the hints after removing the roster. -/
def admit (s p : List UInt8) :
    Option (List UInt8 × List UInt8 × List UInt8) :=
  (check s p).map fun used =>
    let width := 52 * little ((s.drop 76).take 2)
    (p.take width, (p.drop width).take (used - width), p.drop used)

end RosterReference
