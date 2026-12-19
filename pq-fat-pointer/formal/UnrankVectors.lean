import Unrank
open FatPointer.Wots

def main : IO Unit := do
  for bit in [0, 1, 56, 57, 58, 63, 64, 91, 92, 93, 115, 116, 117, 127] do
    for v in [2^bit, 2^bit - 1, 2^128 - 1 - 2^bit] do
      IO.println s!"{v}\t{String.join ((digits v).map toString)}"
  IO.println s!"{2^128-1}\t{String.join ((digits (2^128-1)).map toString)}"
