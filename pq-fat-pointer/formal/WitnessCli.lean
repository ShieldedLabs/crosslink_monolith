import FlatTrace

/-!
Test adapter for the pinned Rust fixture files, never the certificate verifier.
Given a public statement and the actual signatures, check the witness directly.
The bincode batch reader and file I/O are outside the correspondence theorem.
-/

open FlatSpec

private structure FixtureRow where
  member : Member
  signature : Option Signature

private def octetsAt (data : ByteArray) (pos len : Nat) : Option (Octets len) := do
  let chunk := (data.extract pos (pos+len)).toList
  if h : chunk.length = len then some ⟨chunk, h⟩ else none

private def sizeAt (data : ByteArray) (pos : Nat) : Option Nat := do
  return RosterSpec.le (← octetsAt data pos 8).val

private def parse (s : Statement) (data : ByteArray) : Option (Witness s) := do
  guard (s.seats.val ≤ 1024)
  guard ((data.extract 0 206).toList = s.encode.take 206)
  guard ((← sizeAt data 206) = s.seats.val)
  let mut cursor := 214
  let mut rows : Array FixtureRow := #[]
  for _ in [0 : s.seats.val] do
    guard ((← sizeAt data cursor) = 48)
    let member := memberWire.symm (← octetsAt data (cursor+8) 52)
    let present ← data[cursor+60]?
    cursor := cursor + 61
    if present == 1 then
      guard ((← sizeAt data cursor) = 6656)
      let sig ← octetsAt data (cursor+8) 6656
      cursor := cursor + 6664
      rows := rows.push ⟨member, some sig⟩
    else
      guard (present == 0)
      rows := rows.push ⟨member, none⟩
  guard (cursor = data.size)
  if h : rows.size = s.seats.val then
    let row := fun i : Fin s.seats.val => rows[i.val]'(h.symm ▸ i.isLt)
    return ⟨fun i => (row i).member, fun i => (row i).signature⟩
  else none

private def testPair (statement batch : ByteArray) (trace : Bool) : IO (Bool × Bool) := do
  let some s := decodeStatement statement.toList | return (false, false)
  let some w := parse s batch | return (false, false)
  let valid := checkWitness s w
  -- Exercise the independent compression plan on small decoded cases.
  -- Both full fixtures still run every raw signature verification.
  if trace && s.seats.val ≤ 8 then
    if (FlatTrace.program s w).eval != valid then
      throw (IO.userError "disclosed computation disagrees with direct verification")
    return (valid, true)
  return (valid, false)

private def runPairs (trace : Bool) : List String → IO Unit
  | statement :: batch :: rest => do
    let (valid, traced) ← testPair (← IO.FS.readBinFile statement) (← IO.FS.readBinFile batch) trace
    IO.println ((if valid then "accept" else "reject") ++ (if traced then " traced" else ""))
    runPairs trace rest
  | _ => pure ()

def main (args : List String) : IO UInt32 := do
  let trace := args.head? == some "--trace"
  let args := if trace then args.drop 1 else args
  if args.isEmpty || args.length % 2 != 0 then
    IO.eprintln "usage: lean --run WitnessCli.lean [--trace] STATEMENT BATCH [STATEMENT BATCH ...]"
    return 2
  runPairs trace args
  return 0
