import FieldWires

open FatPointer.Blake3 FatPointer.HashRounds.FieldWires

/-- Check the forward coefficient matrix column by column. Each line has
    344 triples of little-endian 32-bit words. The IV column comes last. -/
def checkColumn (input : IO.FS.Stream) (j : Nat) (wires : List Wire) : IO Unit := do
  if wires.length != 344 then throw (IO.userError "bad wire count")
  let mut line := ""
  for w in wires do
    line := line ++ s!"{w.x.toNat} {w.y.toNat} {w.z.toNat} "
  if (← input.getLine) != line ++ "\n" then
    throw (IO.userError s!"wire matrix mismatch at column {j}")

def main : IO Unit := do
  let input ← IO.getStdin
  for h : j in [:11904] do
    checkColumn input j (raw (unit ⟨j, h.upper⟩) false)
  checkColumn input 11904 (raw empty true)
  unless (← input.getLine).isEmpty do throw (IO.userError "extra matrix columns")
  IO.println "Checked all 11,905 columns of the Rust BLAKE3 wire matrix against Lean"
