import SignatureTrace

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

/- The one fixed two-signer bincode fixture used by compression_vectors.
    Read the original bytes, independently of the printed row stream.
    Only the 48-byte keys and the 6,656-byte signatures enter the plan. -/
private def atOffset (data : ByteArray) (pos len : Nat) : Option (FlatSpec.Octets len) := do
  let bs := (data.extract pos (pos + len)).toList
  if h : bs.length = len then some ⟨bs, h⟩ else none

private def expectedCalls (statement data : ByteArray) : Option (Array HashTranscript.Call) := do
  let s ← FlatSpec.decodeStatement statement.toList
  guard (s.seats.val = 2 ∧ data.size = 13664)
  guard ((data.extract 0 214).toList = s.encode.take 206 ++ FlatSpec.littleEndian 8 2)
  let mut calls := #[]
  for i in [:2] do
    let pos := 214 + 6725 * i
    guard ((data.extract pos (pos+8)).toList = FlatSpec.littleEndian 8 48)
    guard ((data.extract (pos+60) (pos+69)).toList = 1 :: FlatSpec.littleEndian 8 6656)
    let key ← atOffset data (pos+8) 48
    let sig ← atOffset data (pos+69) 6656
    let plan := SignatureTrace.program s.vote.identity key sig
    guard (plan.eval = SignatureSpec.publicRoot key)
    let one := plan.calls.toArray
    guard (one.size = 561)
    calls := calls ++ one
  return calls

def checkRow (words : Array Word) (idx : Nat) (expected : Array HashTranscript.Call) : IO Unit := do
  let block : Block := ⟨Vector.ofFn fun i => words[i.val]!,
    Vector.ofFn fun i => words[8 + i.val]!, Vector.ofFn fun i => words[24 + i.val]!⟩
  let claimed : Digest := Vector.ofFn fun i => words[28 + i.val]!
  if idx < 1122 then
    let some call := expected[idx]? | throw (IO.userError "missing reference compression")
    if call.input.key != block.key || call.input.message != block.message ||
        call.input.control != block.control || call.output != claimed then
      throw (IO.userError s!"signature plan mismatch at row {idx}")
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

def main (args : List String) : IO Unit := do
  let [statement, batch] := args | throw (IO.userError "expected pair.public and pair.batch")
  let some calls := expectedCalls (← IO.FS.readBinFile statement) (← IO.FS.readBinFile batch)
    | throw (IO.userError "bad two-signer fixture")
  let input ← IO.getStdin
  for idx in [:1138] do
    checkRow (← parseWords (← input.getLine)) idx calls
  unless (← input.getLine).isEmpty do throw (IO.userError "extra compression rows")
  IO.println "Checked 1,122 signature compressions and 16 corrupted rows against Lean"
  IO.println "Matched 1,122 ordered requests and responses from two signed Lean plans"
