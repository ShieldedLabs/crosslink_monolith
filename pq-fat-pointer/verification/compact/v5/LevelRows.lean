import FlatProtocol

-- Produce the exact Rust test fixture from the independent Lean table.
def main : IO Unit := do
  for mu in List.range' 18 13 do
    let values := (FlatProtocol.queries mu).map toString
    IO.println s!"    &[{String.intercalate ", " values}], // {mu}"
