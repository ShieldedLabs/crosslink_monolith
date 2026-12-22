import FlatProtocol

open FlatProtocol FlatSpec

private def assertOk (yes : Bool) (msg : String) : IO Unit :=
  unless yes do throw (IO.userError msg)

private def read (file : String) : IO Bytes := do
  return (← IO.FS.readBinFile file).data.toList

def main (args : List String) : IO Unit := do
  let [stem] := args | throw (IO.userError "expected fixture stem")
  let mut bound := 0
  for k in [1:1025] do
    let g := shape k
    assertOk (18 ≤ g.mu && g.mu ≤ 30 && g.lanes ≤ 64 && !(levels g).isEmpty) "shape"
    bound := max bound (estimate 1024 k)
  assertOk (bound ≤ cap) "budget exceeded"
  let st ← read (stem ++ ".public")
  let bs ← read (stem ++ ".v4")
  let old ← read (stem ++ ".proof")
  let vector ← read (stem ++ ".fs")
  let some s := decodeStatement st | throw (IO.userError "decode statement")
  let n := s.signers.card
  let pre := 52*s.seats.val + 80*n
  assertOk (bs.length ≤ estimate s.seats.val n) "size"
  let some (body,[]) := parse bs | throw (IO.userError "parse")
  assertOk (encode body == bs) "canonical frame"
  assertOk (bs.take 8 == [67,70,80,4,1,1,0,0]) "wrong profile"
  for i in [:12] do
    assertOk (parse (bs.set i (bs[i]?.getD 0 ^^^ 1))).isNone "marker or length"
  assertOk (parse (bs ++ [0])).isNone "trailing"
  assertOk (parse (bs.dropLast)).isNone "truncated"
  let proof := body.2.val
  let head := st ++ proof.take pre
  let tail := proof.drop pre
  let some es := transcript n head tail | throw (IO.userError "transcript")
  let .digest _ :: .challenge x :: _ := es | throw (IO.userError "initial challenge")
  assertOk (Hash.domain marker ++ littleEndian 24 x == vector) "Rust domain and first challenge"
  assertOk (old.take pre == proof.take pre) "roster or hints changed"
  assertOk ((old.drop pre).take 32 == tail.take 32) "first root changed"
  assertOk (transcript n head (old.drop pre)).isNone "relabelled v3"
  IO.println s!"seats={s.seats.val} signers={n} frame={bs.length} events={es.length} max_estimate={bound}"
  if n ≤ 3 then
    let some w := Disclosed.parse s (← read (stem ++ ".batch"))
      | throw (IO.userError "batch")
    let hs := (proof.take pre).drop (52*s.seats.val)
    assertOk (checkWitness s w && rosterBytes w.roster == proof.take (52*s.seats.val)) "witness"
    assertOk (hints (calls s w) n == some hs) "hints"
    if n == 3 then
      let indices := (List.range s.seats.val).filter s.selected
      assertOk (indices == [3,17,900]) "unexpected sparse bitmap"
      assertOk (3 * signedStake w.roster == 2 * totalStake w.roster + 1) "quorum margin"
    assertOk (transcript n (head.set 0 (head[0]?.getD 0 ^^^ 1)) tail).isNone "changed vote"
    assertOk (transcript n head (tail.set (tail.length-1) (tail.getLast?.getD 0 ^^^ 1))).isNone
      "changed opening"
    let some ((),[]) := (Algebra.equations Algebra.tables (shape n) s w.roster hs).run es
      | throw (IO.userError "equations")
    IO.println s!"signers={n} hints, equations and negative checks passed."
