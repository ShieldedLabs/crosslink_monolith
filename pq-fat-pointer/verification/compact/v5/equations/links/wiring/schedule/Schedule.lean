import FlatProtocol

open FlatProtocol FlatProtocol.Algebra

def main : IO Unit := do
  let cases ← IO.FS.lines "cases.tsv"
  let out ← IO.getStdout
  for line in cases do
    let input := (line.splitOn " ").map fun s => UInt8.ofNat s.toNat!
    unless input.length = 160 do throw <| IO.userError "case length"
    let plan := ((signature (input.take 32) ((input.drop 32).take 48) (input.drop 80)).run {}).2
    out.putStrLn s!"{plan.count} {plan.rules.length}"
    for a in plan.rules.reverse do
      match a.src with
      | .literal x => out.putStrLn s!"{a.call} {a.col} F {x}"
      | .output src k => out.putStrLn s!"{a.call} {a.col} C {src} {k}"
