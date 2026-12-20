import BlincsReference

/-! Exercise every pair of selector labels on two real, public test votes.
    Each cross-height combination must fail even when the labels agree. -/

private def casesFor (st data : ByteArray) (valid : Bool) : IO Unit := do
  let labels : List FlatSuite.Name := [.blincs128, .slincs160, .unknown]
  for expected in labels do
    for submitted in labels do
      let want := valid && expected == .blincs128 && submitted == .blincs128
      unless FlatSuite.check expected submitted st data == want do
        throw (IO.userError "unexpected suite decision")

def main (args : List String) : IO Unit := do
  let [a, b, c, d] := args | throw (IO.userError "expected two pairs of statement and batch files")
  let st₁ ← IO.FS.readBinFile a
  let w₁ ← IO.FS.readBinFile b
  let st₂ ← IO.FS.readBinFile c
  let w₂ ← IO.FS.readBinFile d
  casesFor st₁ w₁ true
  casesFor st₂ w₂ true
  casesFor st₁ w₂ false
  casesFor st₂ w₁ false
  casesFor st₁ (w₁.push 0) false
  casesFor (st₁.push 0) w₁ false
  IO.println "Suite selector passed 54 decisions on six inputs."
