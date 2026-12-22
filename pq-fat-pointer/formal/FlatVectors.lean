import FlatRoster

open FlatRoster

/-- Compact input recipe. Keys encode i, except that duplicate > 0
    aliases the corresponding row with row 0. One stake may differ.
    Each bitmap word is serialized literally. -/
structure Case where
  name : String
  seats : Nat
  words : Nat → Nat
  height : Nat := 10
  precommit : Bool := true
  duplicate : Nat := 0
  base : Nat := 1
  special : Nat := 0
  weight : Nat := 1

def word (n : Nat) : Fin (2^32) :=
  ⟨n % (2^32), Nat.mod_lt _ (by decide)⟩

def emit (c : Case) : IO Unit := do
  let r : Input := {
    seats := c.seats
    height := c.height
    precommit := c.precommit
    key := fun i => if i = c.duplicate then 0 else i
    stake := fun i => word (if i = c.special then c.weight else c.base)
    bitmap := fun w => word (c.words w)
  }
  let bits := String.intercalate "," ((List.range 32).map (fun w => toString (r.bitmap w).val))
  let (s, t) := scan r r.seats
  IO.println (String.intercalate "\t" [
    c.name, toString c.seats, toString c.height, toString c.precommit, toString c.duplicate,
    toString c.base, toString c.special, toString c.weight, bits, toString (count r),
    toString s, toString t, toString (check r)])

def lowBits (n w : Nat) : Nat := 2 ^ min 32 (n - 32*w) - 1

def singletonBit (i w : Nat) : Nat := if w = i / 32 then 2^(i%32) else 0

def main : IO Unit := do
  for n in [0, 1, 2, 3, 31, 32, 33, 63, 64, 65, 1023, 1024, 1025] do
    emit { name := "full", seats := n, words := lowBits n }
    if 0 < n && n < 1024 then
      emit { name := "high-bit", seats := n, words := lowBits (n+1) }
  for i in [0, 1, 30, 31, 32, 33, 63, 64, 1023] do
    let n := i+2 |>.min 1024
    -- Only one bit is set. Its voter owns exactly 2/3, or one unit more.
    for extra in [0, 1] do
      emit { name := "sparse", seats := n, words := singletonBit i,
             special := i, weight := 2*(n-1)+extra }
  let defaultCase : Case := { name := "default", seats := 33, words := lowBits 32 }
  emit { defaultCase with name := "unsigned-zero", special := 32, weight := 0 }
  emit { defaultCase with name := "signed-zero", special := 31, weight := 0 }
  emit { defaultCase with name := "duplicate-signed", duplicate := 31 }
  emit { defaultCase with name := "duplicate-unsigned", duplicate := 32 }
  emit { defaultCase with name := "height-zero", height := 0 }
  emit { defaultCase with name := "wrong-round", precommit := false }
  emit { defaultCase with name := "empty-bitmap", words := fun _ => 0 }
  emit { defaultCase with name := "remote-high-bit", words := fun w => lowBits 32 w + singletonBit 1023 w }
  for n in [682, 683, 1024] do
    emit { name := "max-stake", seats := 1024, words := lowBits n,
           base := 2^32-1, weight := 2^32-1 }
