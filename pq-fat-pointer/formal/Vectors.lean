import FatPointer

open FatPointer

def bit (b : Bool) : Nat := if b then 1 else 0

/-- Structured boundary cases for the same executable predicates used by the proofs. -/
def main : IO Unit := do
  for stake in [0, 1, 37, maxStake] do
    for s in [false, true] do
      for v in [false, true] do
        let result := match seatWeight stake s v with
          | some w => toString w
          | none => "-"
        IO.println s!"seat\t{stake}\t{bit s}\t{bit v}\t{result}"
  for total in [0, 1, 2, 3, 4, 5, 6, 1000, maxStake, 1024 * maxStake] do
    let q := 2 * total / 3
    for signed in [0, q - 1, q, min (q + 1) total, total, total + 1].eraseDups do
      IO.println s!"quorum\t{signed}\t{total}\t{bit (quorum signed total)}"
  for width in [0, 1, 2, 3, 4, 8, 16, 17, 32, 64, 128, 256, 511, 512, 513, 1024] do
    for left in [0, width, 2 * width, 1024 - 2 * width, 1024].eraseDups do
      for right in [left, left + width, left + width + 1].eraseDups do
        IO.println s!"siblings\t{left}\t{right}\t{width}\t{bit (siblings left right width)}"
