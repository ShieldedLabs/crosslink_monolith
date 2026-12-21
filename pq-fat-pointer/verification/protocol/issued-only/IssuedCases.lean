import FlatIssuedPolicy

/-! Tests of the extraction duty only. The native harness regenerates
    and verifies the target. Variants of the history, and the negative
    decision flags, are synthetic. No original signed batch is read. -/

open FlatSpec FlatContract FlatIssued

private def load (file : String) : IO Bytes := do
  return (← IO.FS.readBinFile file).data.toList

private def report (stem name : String) (q : Request) (es : List Notice)
    (past : Nat) (accepted := true) : IO Unit := do
  let rs := (es.take past).filterMap keep
  let label := match duty accepted rs FlatProtocol.cfg q with
    | .prior => "prior"
    | .extract => "extract"
    | .reject => "reject"
  IO.println s!"{stem}\t{name}\t{label}"

def main (args : List String) : IO Unit := do
  let [stem] := args | throw (IO.userError "expected fixture stem")
  let q : Request := ⟨← load (stem ++ ".public"), ← load (stem ++ ".v4")⟩
  let some s := decodeStatement q.statement | throw (IO.userError "invalid statement")
  unless s.encode == q.statement && q.proof.length ≥ 12 && q.proof.take 8 == FlatProtocol.marker do
    throw (IO.userError "bad fixture")
  let c := FlatProtocol.cfg
  let issued := fun r => Notice.service c (some r)
  let hit := issued q
  let test := fun name es => report stem name q es es.length true
  let pair := fun name r => test name [issued r]
  let st := fun i => { q with statement := q.statement.modify i (· ^^^ 1) }
  let pr := fun i => { q with proof := q.proof.modify i (· ^^^ 1) }
  test "exact" [hit]
  test "duplicate" [hit, hit]
  test "absent" []
  test "import" [.inbox q]
  test "private" [.outside (some q)]
  test "submission" [.submitted q, .submitted q]
  test "failed" [.service c none]
  report stem "future" q [.inbox q, .submitted q, hit] 1
  report stem "earlier" q [hit, .submitted q, .inbox q] 1
  test "version" [.service { c with version := c.version + 1 } (some q)]
  test "profile" [.service { c with profile := c.profile + 1 } (some q)]
  test "suite" [.service { c with parameters := c.parameters.modify 0 (· ^^^ 1) } (some q)]
  test "parameters" [.service { c with parameters := c.parameters ++ [0] } (some q)]
  pair "vote" (st 0)
  pair "seats" (st 76)
  pair "bitmap" (st 78)
  pair "root" (st 206)
  pair "short-statement" { q with statement := q.statement.dropLast }
  pair "long-statement" { q with statement := q.statement ++ [0] }
  pair "proof-first" (pr 0)
  pair "proof-middle" (pr (q.proof.length / 2))
  pair "proof-last" (pr (q.proof.length - 1))
  pair "short-proof" { q with proof := q.proof.dropLast }
  pair "long-proof" { q with proof := q.proof ++ [0] }
  test "split-across-records" [issued (st 78), issued (pr 12)]
  test "miss-then-hit" [issued (st 78), .inbox q, hit]
  report stem "rejected-exact" q [hit] 1 false
  report stem "rejected-absent" q [] 0 false
