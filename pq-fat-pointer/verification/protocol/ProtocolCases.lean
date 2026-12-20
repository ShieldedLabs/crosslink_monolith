import FlatProtocol

open FlatProtocol FlatSpec

private def assertOk (yes : Bool) (msg : String) : IO Unit :=
  unless yes do throw (IO.userError msg)

def main (args : List String) : IO Unit := do
  let [a,b,c] := args | throw (IO.userError "expected a statement, proof and batch")
  let mut bound := 0
  for k in [1:1025] do
    let g := shape k
    assertOk (18 ≤ g.mu && g.mu ≤ 30 && g.lanes ≤ 64 && !(levels g).isEmpty) "shape"
    bound := max bound (estimate 1024 k)
  assertOk (bound ≤ cap) "budget exceeded"
  let st := (← IO.FS.readBinFile a).data.toList
  let proof := (← IO.FS.readBinFile b).data.toList
  let some s := decodeStatement st | throw (IO.userError "decode statement")
  let n := s.signers.card
  let pre := 52*s.seats.val + 80*n
  let head := st ++ proof.take pre
  let tail := proof.drop pre
  let some body := frame proof | throw (IO.userError "frame")
  let bs := encode body
  assertOk (bs.length ≤ estimate s.seats.val n) "size"
  let some (decoded,[]) := parse bs | throw (IO.userError "parse")
  assertOk (decoded.2.val == proof) "round trip"
  for i in [0,3,4,5,6,7,8] do
    assertOk (parse (bs.set i (bs[i]?.getD 0 ^^^ 1))).isNone "marker or length"
  assertOk (parse (bs ++ [0])).isNone "trailing"
  assertOk (parse (bs.dropLast)).isNone "truncated"
  let some es := transcript n head tail | throw (IO.userError "transcript")
  IO.println s!"signers={n} frame={bs.length} events={es.length} max_estimate={bound}"
  if n ≤ 2 then
    let some w := Disclosed.parse s (← IO.FS.readBinFile c).data.toList
      | throw (IO.userError "batch")
    let hs := (proof.take pre).drop (52*s.seats.val)
    assertOk (checkWitness s w && rosterBytes w.roster == proof.take (52*s.seats.val)) "witness"
    assertOk (hints (calls s w) n == some hs) "hints"
    assertOk (transcript n (head.set 0 (head[0]?.getD 0 ^^^ 1)) tail).isNone "changed vote"
    assertOk (transcript n head (tail.set (tail.length-1) (tail.getLast?.getD 0 ^^^ 1))).isNone
      "changed opening"
    let some ((),[]) := (Algebra.equations Algebra.tables (shape n) s w.roster hs).run es
      | throw (IO.userError "equations")
    IO.println s!"signers={n} hints, equations and negative checks passed."
