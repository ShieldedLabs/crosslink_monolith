import FlatWitness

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

private def testPair (statement batch : ByteArray) : Bool :=
  match decodeStatement statement.toList with
  | none => false
  | some s =>
    match parse s batch with
    | none => false
    | some w => checkWitness s w

private def runPairs : List String → IO Unit
  | statement :: batch :: rest => do
    let valid := testPair (← IO.FS.readBinFile statement) (← IO.FS.readBinFile batch)
    IO.println (if valid then "accept" else "reject")
    runPairs rest
  | _ => pure ()

def main (args : List String) : IO UInt32 := do
  if args.isEmpty || args.length % 2 != 0 then
    IO.eprintln "usage: lean --run WitnessCli.lean STATEMENT BATCH [STATEMENT BATCH ...]"
    return 2
  runPairs args
  return 0
