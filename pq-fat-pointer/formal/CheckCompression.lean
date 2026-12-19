import Compression

open FatPointer.Blake3

/-- Decode the stream from engine/examples/compression_vectors.rs without
    silently reducing out-of-range words modulo 2^32. -/
def parseWords (line : String) : IO (Array Word) := do
  let mut words := #[]
  for token in line.splitToList (·.isWhitespace) do
    if token.isEmpty then continue
    let some n := token.toNat? | throw (IO.userError "invalid word")
    if n ≥ 2^32 then throw (IO.userError "word overflow")
    words := words.push (BitVec.ofNat 32 n)
  if words.size != 36 + 336 + 344 * 3 then throw (IO.userError "bad compression row length")
  return words

def checkRow (words : Array Word) (idx : Nat) : IO Unit := do
  let block : Block := ⟨Vector.ofFn fun i => words[i.val]!,
    Vector.ofFn fun i => words[8 + i.val]!, Vector.ofFn fun i => words[24 + i.val]!⟩
  let claimed : Digest := Vector.ofFn fun i => words[28 + i.val]!
  let tape := (words.extract 36 (36 + 336)).toList
  let badOutput := idx ≥ 1122 && idx % 2 == 0
  let badCarry := idx ≥ 1122 && idx % 2 == 1
  if (claimed != compress block) != badOutput then
    throw (IO.userError s!"digest mismatch at row {idx}")
  if (tape != carries block) != badCarry then
    throw (IO.userError s!"carry mismatch at row {idx}")
  let gates := wires block tape claimed
  if gates.length != 344 then throw (IO.userError "wrong number of gate groups")
  let mut rejected := false
  for w in gates, i in [:344] do
    let j := 372 + 3 * i
    if w.x != words[j]! || w.y != words[j+1]! || w.z != words[j+2]! then
      throw (IO.userError s!"wire mismatch at row {idx}, group {i}")
    if (w.x &&& w.y) != w.z then rejected := true
  if rejected != (badOutput || badCarry) then
    throw (IO.userError s!"unexpected gate result at row {idx}")

def main : IO Unit := do
  let input ← IO.getStdin
  for idx in [:1138] do
    checkRow (← parseWords (← input.getLine)) idx
  unless (← input.getLine).isEmpty do throw (IO.userError "extra compression rows")
  IO.println "Checked 1,122 signature compressions and 16 corrupted rows against Lean"
