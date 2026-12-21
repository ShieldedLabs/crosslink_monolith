import FlatPublicView

/-! Test transport for the public view. No signed input, prover state or
    earlier trace enters this adapter. A projection is not a verifier. -/

open FlatSpec FlatProtocol FlatAccess

private def insist (ok : Bool) (why : String) : IO Unit :=
  unless ok do throw (IO.userError why)

private def readPublic (file : String) : IO Bytes := do
  return (← IO.FS.readBinFile file).data.toList

private def eventBytes (e : Event) : IO Bytes := do
  match e with
  | .digest d =>
    insist (d.length == 32) "digest size"
    return 0 :: d
  | .value x | .challenge x =>
    insist (x < 2^192) "scalar size"
    let tag := match e with | .value _ => 1 | _ => 2
    return tag :: littleEndian 24 x
  | .nonce x =>
    insist (x < 2^64) "nonce size"
    return 3 :: littleEndian 8 x
  | .opening v indices rows =>
    let fields := [v.folds, v.remaining, v.depth, v.count, v.words]
    insist (fields.all (· < 2^64) && v.depth ≤ 64) "opening dimensions"
    insist (indices.length == v.count && rows.length == v.count) "opening count"
    insist (indices.all (· < 2^v.depth)) "index range"
    insist (rows.all fun row => row.length == 8*v.words) "row size"
    let pairs := (indices.zip rows).flatMap fun (i, row) => littleEndian 8 i ++ row
    return 4 :: (fields.flatMap (littleEndian 8) ++ [(if v.final then 1 else 0)] ++ pairs)

private def runPair (st frame : Bytes) (out : String) : IO Unit := do
  let some ⟨s, v⟩ := inspect ⟨st, frame⟩ | throw (IO.userError "no public view")
  let head := s.encode ++ rosterBytes v.rows ++ v.hints.val
  let events := (← v.events.mapM eventBytes).flatten
  let bytes := head ++ events
  IO.FS.writeBinFile out ⟨bytes.toArray⟩
  let mut roots := 0
  let mut values := 0
  let mut samples := 0
  let mut nonces := 0
  let mut openings := 0
  let mut rows := 0
  for e in v.events do
    match e with
    | .digest _ => roots := roots + 1
    | .value _ => values := values + 1
    | .challenge _ => samples := samples + 1
    | .nonce _ => nonces := nonces + 1
    | .opening _ qs _ =>
      openings := openings + 1
      rows := rows + qs.length
  insist (openings == nonces && openings == (levels (shape s.signers.card)).length) "level count"
  insist (v.events.length == roots + values + samples + nonces + openings) "event count"
  IO.println s!"{s.seats.val} {s.signers.card} {roots} {values} {samples} {nonces} {openings} {rows} {v.events.length} {bytes.length}"

def main (args : List String) : IO Unit := do
  let [statement, packet, out] := args | throw (IO.userError "expected public statement, v4 proof and output")
  let st ← readPublic statement
  let proof ← readPublic packet
  for i in [:12] do
    insist (inspect ⟨st, proof.modify i (· ^^^ 1)⟩).isNone "header change"
  insist (inspect ⟨st, proof ++ [0]⟩).isNone "extra data"
  insist (inspect ⟨st, proof.dropLast⟩).isNone "truncated frame"
  insist (inspect ⟨st.dropLast, proof⟩).isNone "truncated statement"
  insist (inspect ⟨st ++ [0], proof⟩).isNone "extra statement data"
  runPair st proof out
