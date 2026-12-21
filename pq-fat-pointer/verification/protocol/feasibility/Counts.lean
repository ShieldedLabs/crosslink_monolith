import FlatFeasibility

def main : IO Unit := do
  for mu in [18:31] do
    IO.println s!"{mu} {FlatProtocol.queries mu} {FlatFeasibility.directCounts mu}"
