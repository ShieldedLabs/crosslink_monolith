import Wots

open FatPointer.Wots

/-- The five possible digits. Columns encode the four gates in increasing
step order, then the steps called by the optimized verifier. -/
def main : IO Unit := do
  for d in List.range 5 do
    let gates := String.join ((List.range 4).map fun s => if active d s then "1" else "0")
    IO.println s!"{d}\t{gates}\t{steps d}"
