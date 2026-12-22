import Blake3

open Clean FatPointer.Blake3

/-- All assignments to the carry relation, including wrong carry-outs. -/
def main : IO Unit := do
  for x in ([0, 1] : List Nat) do
    for y in ([0, 1] : List Nat) do
      for cin in ([0, 1] : List Nat) do
        for cout in ([0, 1] : List Nat) do
          let s := (output (x : F 2) (y : F 2) (cin : F 2)).val
          let ok := if x + y + cin = s + 2 * cout then 1 else 0
          IO.println s!"{x}\t{y}\t{cin}\t{cout}\t{s}\t{ok}"
