import FlatIssuedInbox

/-! Accounting on public lengths. The two cost schedules are synthetic. -/

open FlatSpec FlatContract FlatIssued

private def zero : Cost := ⟨0, 0, 0, 0, 0, 0, 0, 0, 0⟩

private def showRow (name : String) (o : Option Request) (called work : Bool) : IO Unit := do
  let setup : Cost := if work then ⟨2, 3, 5, 7, 11, 13, 17, 19, 23⟩ else zero
  let extra : Cost := if work then ⟨29, 31, 37, 41, 43, 47, 53, 59, 61⟩ else zero
  let b := Inbox.meter o called setup extra
  let fields := [b.steps, b.storageBits, b.adviceBits, b.hashQueries, b.signingQueries,
    b.provingQueries, b.gates, b.qubits, b.coherentHashQueries]
  let cols := [name, if called then "call" else "preload", if work then "work" else "base"]
  IO.println (String.intercalate "\t" (cols ++ fields.map toString))

private def report (name : String) (o : Option Request) : IO Unit := do
  for called in [false, true] do
    for work in [false, true] do showRow name o called work

def main (args : List String) : IO Unit := do
  for f in args do
    let st ← IO.FS.readBinFile (f ++ ".public")
    let pr ← IO.FS.readBinFile (f ++ ".v4")
    report f (some ⟨st.data.toList, pr.data.toList⟩)
  report "absent" none
  report "empty" (some ⟨[], []⟩)
  for n in [1048576, 1048577] do
    report s!"proof-{n}" (some ⟨List.replicate 238 0, List.replicate n 0⟩)
